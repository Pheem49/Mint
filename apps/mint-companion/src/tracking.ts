export interface Point2D {
  x: number
  y: number
}

export interface BoundingRect {
  left: number
  top: number
  width: number
  height: number
}

export interface StatusGesture {
  angleZ: number
  angleY: number
}

/**
 * Calculates a normalized (-1 to 1) gaze coordinate targeting the pointer relative
 * to the character's facial center, clamped smoothly within the unit circle.
 */
export function calculateGazeTarget(
  pointer: Point2D,
  bounds: BoundingRect,
  faceCenterYRatio = 0.42
): Point2D {
  if (
    isNaN(pointer.x) ||
    isNaN(pointer.y) ||
    !isFinite(pointer.x) ||
    !isFinite(pointer.y) ||
    bounds.width <= 0 ||
    bounds.height <= 0
  ) {
    return { x: 0, y: 0 }
  }

  const centerX = bounds.left + bounds.width * 0.5
  const centerY = bounds.top + bounds.height * faceCenterYRatio

  const rawX = (pointer.x - centerX) / (bounds.width * 0.5)
  // In Live2D Cubism, positive Y is looking up, negative Y is looking down.
  const rawY = (centerY - pointer.y) / (bounds.height * 0.5)

  const distance = Math.hypot(rawX, rawY)
  if (distance <= 1) {
    return { x: rawX, y: rawY }
  }

  return {
    x: rawX / distance,
    y: rawY / distance,
  }
}

/**
 * Smoothly interpolates the current gaze towards the target gaze with a deadzone
 * that snaps to target to eliminate microscopic jitter when the mouse is still.
 */
export function smoothGaze(
  current: Point2D,
  target: Point2D,
  factor: number,
  deadzone = 0.005
): Point2D {
  const curX = isNaN(current.x) || !isFinite(current.x) ? 0 : current.x
  const curY = isNaN(current.y) || !isFinite(current.y) ? 0 : current.y
  const tgtX = isNaN(target.x) || !isFinite(target.x) ? 0 : target.x
  const tgtY = isNaN(target.y) || !isFinite(target.y) ? 0 : target.y

  const dx = tgtX - curX
  const dy = tgtY - curY
  const distance = Math.hypot(dx, dy)

  if (distance <= deadzone) {
    return { x: tgtX, y: tgtY }
  }

  const clampedFactor = Math.max(0, Math.min(1, factor))
  return {
    x: curX + dx * clampedFactor,
    y: curY + dy * clampedFactor,
  }
}

/**
 * Calculates a smooth gesture (head tilt and nod) for the active status.
 * Instead of continuous, never-ending sine oscillations, each gesture has an
 * expressive peak and a smooth decay envelope that settles back to neutral.
 */
export function calculateStatusGesture(
  status: string | undefined,
  elapsedSeconds: number,
  options?: { maxDuration?: number }
): StatusGesture {
  const maxDuration = options?.maxDuration ?? 2.5

  if (
    !status ||
    status === 'idle' ||
    elapsedSeconds < 0 ||
    elapsedSeconds >= maxDuration
  ) {
    return { angleZ: 0, angleY: 0 }
  }

  const decay = Math.max(0, 1 - elapsedSeconds / maxDuration)

  switch (status) {
    case 'thinking': {
      // Gentle curiosity tilt, decaying smoothly
      const angleZ = Math.sin(elapsedSeconds * Math.PI) * 6 * decay
      const angleY = Math.sin(elapsedSeconds * Math.PI * 0.5) * 2.5 * decay
      return { angleZ, angleY }
    }
    case 'working': {
      // Focused micro-nod and subtle lean
      const angleZ = Math.sin(elapsedSeconds * Math.PI * 1.5) * 3 * decay
      const angleY = Math.sin(elapsedSeconds * Math.PI * 1.5) * 4 * decay
      return { angleZ, angleY }
    }
    case 'responding': {
      // Affirmative talking nod
      const angleZ = Math.sin(elapsedSeconds * Math.PI) * 3 * decay
      const angleY = Math.sin(elapsedSeconds * Math.PI * 2) * 5 * decay
      return { angleZ, angleY }
    }
    case 'completed': {
      const completionDuration = Math.min(maxDuration, 1.0)
      if (elapsedSeconds < completionDuration) {
        const nodDecay = 1 - elapsedSeconds / completionDuration
        const angleY = Math.sin(elapsedSeconds * Math.PI * 2) * 9 * nodDecay
        return { angleZ: 0, angleY }
      }
      return { angleZ: 0, angleY: 0 }
    }
    default:
      return { angleZ: 0, angleY: 0 }
  }
}

export type InteractionGesture = {
  angleX: number
  angleY: number
  angleZ: number
  bodyAngleZ: number
  bodyX: number
  bodyY: number
  bodyZ: number
  eyeSmile: number
  pout: number
  earTwitch: number
  expressionOverride: string | null
}

const ZERO_INTERACTION: InteractionGesture = {
  angleX: 0,
  angleY: 0,
  angleZ: 0,
  bodyAngleZ: 0,
  bodyX: 0,
  bodyY: 0,
  bodyZ: 0,
  eyeSmile: 0,
  pout: 0,
  earTwitch: 0,
  expressionOverride: null,
}

export function calculateInteractionGesture(
  area: string | undefined,
  elapsedSeconds: number,
  durationSeconds = 2.0
): InteractionGesture {
  if (!area || elapsedSeconds < 0 || elapsedSeconds >= durationSeconds) {
    return ZERO_INTERACTION
  }

  const decay = Math.max(0, 1 - elapsedSeconds / durationSeconds)
  const expActive = elapsedSeconds < 1.6
  const earWave = Math.sin(elapsedSeconds * Math.PI * 5) * decay
  const smoothCurve = Math.sin((elapsedSeconds / durationSeconds) * Math.PI)

  switch (area) {
    case 'head':
      return {
        angleX: 0,
        angleY: Math.sin(elapsedSeconds * Math.PI * 3) * 9 * decay,
        angleZ: smoothCurve * 8,
        bodyAngleZ: smoothCurve * 4,
        bodyX: 0,
        bodyY: Math.sin(elapsedSeconds * Math.PI * 2) * 3 * decay,
        bodyZ: 0,
        eyeSmile: 0.85 * decay,
        pout: 0,
        earTwitch: earWave * 0.7,
        expressionOverride: expActive ? 'Click' : null,
      }
    case 'cheek':
      return {
        angleX: smoothCurve * 6,
        angleY: smoothCurve * 3,
        angleZ: smoothCurve * 10,
        bodyAngleZ: smoothCurve * 7,
        bodyX: smoothCurve * 6,
        bodyY: 0,
        bodyZ: 0,
        eyeSmile: 0,
        pout: 0.9 * decay,
        earTwitch: earWave * 0.4,
        expressionOverride: expActive ? 'Click' : null,
      }
    case 'left hand':
      return {
        angleX: -smoothCurve * 5,
        angleY: smoothCurve * 3,
        angleZ: -smoothCurve * 7,
        bodyAngleZ: -smoothCurve * 8,
        bodyX: -smoothCurve * 7,
        bodyY: 0,
        bodyZ: 0,
        eyeSmile: 0.4 * decay,
        pout: 0,
        earTwitch: 0,
        expressionOverride: null,
      }
    case 'right hand':
      return {
        angleX: smoothCurve * 5,
        angleY: smoothCurve * 3,
        angleZ: smoothCurve * 7,
        bodyAngleZ: smoothCurve * 8,
        bodyX: smoothCurve * 7,
        bodyY: 0,
        bodyZ: 0,
        eyeSmile: 0.4 * decay,
        pout: 0,
        earTwitch: 0,
        expressionOverride: null,
      }
    case 'body':
      return {
        angleX: 0,
        angleY: smoothCurve * 6,
        angleZ: smoothCurve * 6,
        bodyAngleZ: smoothCurve * 6,
        bodyX: smoothCurve * 4,
        bodyY: smoothCurve * 4,
        bodyZ: 0,
        eyeSmile: 0.35 * decay,
        pout: 0,
        earTwitch: earWave * 0.5,
        expressionOverride: expActive ? 'Click' : null,
      }
    case 'lower body':
      return {
        angleX: 0,
        angleY: -smoothCurve * 8,
        angleZ: -smoothCurve * 7,
        bodyAngleZ: -smoothCurve * 7,
        bodyX: -smoothCurve * 5,
        bodyY: -smoothCurve * 6,
        bodyZ: 0,
        eyeSmile: 0,
        pout: 0.8 * decay,
        earTwitch: earWave * 0.9,
        expressionOverride: expActive ? 'Dazed' : null,
      }
    default:
      return ZERO_INTERACTION
  }
}

export function calculateAmbientMotion(timeSeconds: number): { breath: number; earIdle: number } {
  const breath = 0.5 + 0.5 * Math.sin(timeSeconds * 1.4)
  // Occasional gentle ear sway
  const earIdle = Math.sin(timeSeconds * 0.9) * 0.15
  return { breath, earIdle }
}
