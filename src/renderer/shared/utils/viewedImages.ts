import type { AgentProgress, McpArtifact } from '../types'

/** view_image returns an inline image, optionally followed by post-tool hook notes. */
export function viewedImageDataUri(result: string): string | null {
  const firstLine = result.trim().split('\n', 1)[0].trim()
  return /^data:image\/(?:png|jpeg|gif|webp|svg\+xml);base64,[A-Za-z0-9+/]+={0,2}$/.test(firstLine)
    ? firstLine : null
}

/** Returns true for temporary CLI-bridge mirror files of user-attached images (already shown on the user bubble). */
export function isUserAttachmentMirrorPath(path: string | undefined): boolean {
  if (!path) return false
  const name = path.replaceAll('\\', '/').split('/').at(-1) || ''
  return /^mint-cli-img-\d+-\d+\.[a-z0-9]+$/i.test(name)
}

export interface ViewedImageItem {
  id: string
  src?: string
  artifactId?: string
  path: string
  name: string
  /** Size, dimensions and origin, when the image is a stored artifact. */
  artifact?: McpArtifact
}

/**
 * Every image a turn brought in: opened with view_image, captured by a browser
 * or CLI provider, or returned by an MCP tool. Each stored image appears once.
 */
export function viewedImagesFrom(progress: AgentProgress[]): ViewedImageItem[] {
  const images = new Map<string, ViewedImageItem>()
  const artifactsByCallId = new Map<string, McpArtifact>()
  const artifactsById = new Map<string, McpArtifact>()

  progress.forEach(event => {
    if (event.type === 'ToolArtifacts') {
      for (const artifact of event.data.artifacts) {
        if (artifact.kind === 'image') {
          artifactsById.set(artifact.id, artifact)
          if (event.data.callId) artifactsByCallId.set(event.data.callId, artifact)
          if (artifact.callId) artifactsByCallId.set(artifact.callId, artifact)
        }
      }
    }
  })

  let anonymousCount = 0
  const handledCallIds = new Set<string>()
  const handledArtifactIds = new Set<string>()

  progress.forEach(event => {
    if (event.type !== 'ToolEnd' || event.data.action !== 'view_image'
      || (event.data.status && event.data.status !== 'success')) return

    const callId = event.data.callId
    const path = typeof event.data.input.path === 'string' ? event.data.input.path : ''
    const fallbackName = path.replaceAll('\\', '/').split('/').at(-1) || 'Image'
    const id = callId || `view-image-${anonymousCount++}`

    // 1. Try inline data URI first (legacy or direct)
    const src = viewedImageDataUri(event.data.result)
    if (src) {
      if (callId) handledCallIds.add(callId)
      images.set(id, { id, src, path, name: fallbackName })
      return
    }

    // 2. Check if there is an artifact associated with this callId or mentioned in result
    let artifact = (callId ? artifactsByCallId.get(callId) : undefined)
    if (!artifact) {
      const match = event.data.result.match(/artifactId:\s*([a-f0-9-]+)/i)
      if (match) {
        artifact = artifactsById.get(match[1])
      }
    }

    if (artifact) {
      if (callId) handledCallIds.add(callId)
      handledArtifactIds.add(artifact.id)
      images.set(id, {
        id,
        artifactId: artifact.id,
        path: path || artifact.name,
        name: artifact.name || fallbackName,
        artifact,
      })
    }
  })

  // 3. Images no view_image call accounts for: captures, MCP results, and views
  // whose ToolEnd was compacted or delayed.
  for (const artifact of artifactsById.values()) {
    if (handledArtifactIds.has(artifact.id)) continue
    if (artifact.server === 'view_image' && artifact.callId && handledCallIds.has(artifact.callId)) continue
    images.set(artifact.id, {
      id: artifact.id,
      artifactId: artifact.id,
      path: artifact.name,
      name: artifact.name || 'Image',
      artifact,
    })
  }

  return [...images.values()]
}

