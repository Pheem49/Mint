export interface PastedBlock {
  token: string
  text: string
}

export function insertPastedText(value: string, start: number, end: number, text: string) {
  const normalized = text.replace(/\r\n?/g, '\n')
  return {
    value: value.slice(0, start) + normalized + value.slice(end),
    text: normalized,
    caret: start + normalized.length,
    collapsed: normalized.replace(/\n$/, '').split('\n').length > 6,
  }
}

export function pastedTextLabel(text: string) {
  return `[Pasted Content ${Array.from(text).length} chars]`
}

export function makePasteToken(text: string, existingTokens: string[]): string {
  const base = pastedTextLabel(text)
  if (!existingTokens.includes(base)) return base
  const count = Array.from(text).length
  let index = 2
  while (existingTokens.includes(`[Pasted Content ${count} chars #${index}]`)) {
    index += 1
  }
  return `[Pasted Content ${count} chars #${index}]`
}

export function expandPasteTokens(displayValue: string, pastes: PastedBlock[]): string {
  let result = displayValue
  for (const paste of pastes) {
    result = result.replace(paste.token, () => paste.text)
  }
  return result
}

export function collapsePasteTokens(fullValue: string, pastes: PastedBlock[]): string {
  let result = fullValue
  for (const paste of pastes) {
    result = result.replace(paste.text, () => paste.token)
  }
  return result
}

export function pruneMissingPastes(displayValue: string, pastes: PastedBlock[]): PastedBlock[] {
  return pastes.filter((paste) => displayValue.includes(paste.token))
}

export function splitDisplayValueByTokens(
  displayValue: string,
  tokens: string[],
): Array<{ text: string; isToken: boolean }> {
  if (tokens.length === 0 || !displayValue) {
    return displayValue ? [{ text: displayValue, isToken: false }] : []
  }
  const escaped = tokens.map((token) => token.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'))
  const pattern = new RegExp(`(${escaped.join('|')})`, 'g')
  const tokenSet = new Set(tokens)
  return displayValue
    .split(pattern)
    .filter(Boolean)
    .map((part) => ({ text: part, isToken: tokenSet.has(part) }))
}
