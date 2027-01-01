import { useEffect, useState, type ReactNode } from 'react'
import './Mintlet.css'

const GREETING_STEP_MS = 900
const LEAF = 'M184 8C160 5 140 9 125 17L124 7C106 11 90 20 79 33L77 23C60 32 46 48 39 68L33 59C20 80 12 110 19 132C22 143 27 150 33 154C24 167 17 180 14 192C12 203 27 204 29 195C34 183 41 172 50 164C78 182 115 181 139 159L131 153C150 144 165 130 173 114L163 111C174 98 183 82 186 65L176 67C183 48 186 28 184 8Z'

type Face = 'prompt' | 'wink' | 'happy'

const faces: Record<Face, ReactNode> = {
  prompt: <><path d="m66 84 22 17-22 17" /><path className="mintlet-cursor" d="M103 118h31" /></>,
  wink: <><path d="M72 92v14" /><path d="M106 101h26" /></>,
  happy: <><path d="m58 110 13-17 13 17" /><path d="m108 110 13-17 13 17" /></>,
}

/** Mint's character; the artwork is in assets/characters/mintlet. A click makes it wink, then smile,
 * then go back to its `rest` face. */
export function Mintlet({ size = 96, rest = 'prompt' }: { size?: number; rest?: Face }) {
  const [face, setFace] = useState(rest)

  useEffect(() => {
    if (face === rest) return
    const timer = setTimeout(() => setFace(face === 'wink' ? 'happy' : rest), GREETING_STEP_MS)
    return () => clearTimeout(timer)
  }, [face, rest])

  return (
    <button type="button" className="mintlet" onClick={() => setFace(rest === 'wink' ? 'happy' : 'wink')} aria-label="Say hi to Mint">
      <svg width={size} height={size} viewBox="-4 0 208 208" aria-hidden="true">
        <path className="mintlet-body" d={LEAF} />
        <path className="mintlet-vein" d="M40 158C56 146 66 140 78 136M150 46 166 28M136 60l1-20M148 72l20-3" />
        <g className="mintlet-face">{faces[face]}</g>
      </svg>
    </button>
  )
}
