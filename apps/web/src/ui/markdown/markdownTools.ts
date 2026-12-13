import { Bold, Code, Italic, TextQuote } from 'lucide-react'

import type { IconGlyph } from '../icons'
import type { FormatAction } from './editing'

export const tools: { action: FormatAction; label: string; icon: IconGlyph; key?: string }[] = [
  { action: 'bold', label: 'Bold', icon: Bold, key: 'b' },
  { action: 'italic', label: 'Italic', icon: Italic, key: 'i' },
  { action: 'code', label: 'Code', icon: Code },
  { action: 'link', label: 'Link', icon: 'link', key: 'k' },
  { action: 'bullet', label: 'Bulleted list', icon: 'list' },
  { action: 'checklist', label: 'Checklist', icon: 'checklist' },
  { action: 'quote', label: 'Quote', icon: TextQuote },
]

export function markdownShortcut(key: string) {
  return tools.find((tool) => tool.key === key.toLowerCase())?.action
}
