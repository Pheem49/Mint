import { createContext } from 'react'
import type { ArtifactFile } from '../../utils/artifacts'

/** Opens a file in the Tools panel. Cards are rendered from message text, too deep to pass a prop. */
export const OpenArtifactContext = createContext<((artifact: ArtifactFile) => void) | undefined>(undefined)
