import { BookOpen, Box, Camera, Compass, Cpu, Database, Flag, Globe, Leaf, Music, Rocket, Target } from 'lucide-react'

import type { IconGlyph } from '../ui/icons'
import { SWATCHES } from '../ui/identityModel'

// These names are part of the space_create and space_update contract. Keep the
// stored value independent of the icon library, and only render known pairs.
export const symbols = {
  layers: 'layers', rocket: Rocket, compass: Compass, box: Box, globe: Globe, flag: Flag,
  branch: 'branch', terminal: 'terminal', bot: 'bot', database: Database, cpu: Cpu, chart: 'chart',
  palette: 'palette', pen: 'whiteboard', camera: Camera, book: BookOpen, music: Music, star: 'star',
  team: 'users', messages: 'messages', board: 'board', folder: 'folder', target: Target, leaf: Leaf,
} satisfies Record<string, IconGlyph>

export type SymbolName = keyof typeof symbols
export const symbolNames = Object.keys(symbols) as SymbolName[]

export function projectSymbol(icon?: string | null) {
  if (!icon) return null
  const [name, color, extra] = icon.split(':')
  const symbol = symbolNames.find((candidate) => candidate === name)
  const swatch = SWATCHES.find((candidate) => candidate === color)
  return symbol && swatch && extra === undefined ? { symbol, swatch } : null
}
