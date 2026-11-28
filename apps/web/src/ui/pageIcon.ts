import { createContext } from 'react'

import type { IconGlyph } from './icons'

/**
 * The icon a frame already shows for the page it holds (the settings
 * navigation's): the page's header takes it, so the two always match.
 */
export const PageIconContext = createContext<IconGlyph | null>(null)
