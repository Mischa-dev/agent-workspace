// "Keep a copy here" (AWD-340): what an embed shows now, written into the
// page as the page's own content. A table of values becomes a table; a
// picture is drawn once to a PNG and added as a file of the page, so
// nothing of the source is read again when the page is opened.
import type { JSONContent } from '@tiptap/core'

import type { EmbedCopy } from '../../modules/define'
import { safeHref } from '../../ui/markdown/parse'

type Picture = Extract<EmbedCopy, { kind: 'picture' }>
type Table = Extract<EmbedCopy, { kind: 'table' }>

/** The widest a kept picture is drawn. */
const MAX_WIDTH = 2400

const paragraph = (text: string): JSONContent => ({ type: 'paragraph', content: text ? [{ type: 'text', text }] : [] })

/** The values as a table of the page, the first row naming the columns. */
export function tableContent(copy: Table): JSONContent {
  const row = (cells: string[], type: 'tableHeader' | 'tableCell'): JSONContent => ({ type: 'tableRow', content: cells.map((text) => ({ type, content: [paragraph(text)] })) })
  return { type: 'table', content: [row(copy.header, 'tableHeader'), ...copy.rows.map((cells) => row(cells, 'tableCell'))] }
}

/** Says where the copy came from and when, with a link back for whoever may open the source. */
export function captionContent(from: string, href: string, when: Date, cut?: string): JSONContent {
  const link = safeHref(href)
  const day = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium' }).format(when)
  return {
    type: 'paragraph',
    content: [
      { type: 'text', text: 'Copied from ' },
      { type: 'text', text: from, marks: link ? [{ type: 'link', attrs: { href: link.href } }] : [] },
      { type: 'text', text: ` on ${day}.${cut ? ` ${cut[0].toUpperCase()}${cut.slice(1)}.` : ''}` },
    ],
  }
}

/** A drawing's size from what it says of itself. */
export function sizeOf(svg: string): { width: number; height: number } | null {
  const head = /<svg\b[^>]*>/i.exec(svg)?.[0] ?? ''
  const number = (name: string) => Number(new RegExp(`\\b${name}="([0-9.]+)(?:px)?"`, 'i').exec(head)?.[1])
  const [width, height] = [number('width'), number('height')]
  if (width > 0 && height > 0) return { width, height }
  const box = /\bviewBox="[-0-9.]+[ ,]+[-0-9.]+[ ,]+([0-9.]+)[ ,]+([0-9.]+)"/i.exec(head)
  return box && Number(box[1]) > 0 && Number(box[2]) > 0 ? { width: Number(box[1]), height: Number(box[2]) } : null
}

/** The drawing as a PNG file on a white ground, at twice its size for sharp screens. */
export async function pictureFile(copy: Picture): Promise<File> {
  const size = copy.width && copy.height ? { width: copy.width, height: copy.height } : sizeOf(copy.svg)
  if (!size) throw new Error('The picture has no size to draw it at.')
  const image = new Image()
  image.decoding = 'async'
  await new Promise<void>((resolve, reject) => {
    image.onload = () => resolve()
    image.onerror = () => reject(new Error('The picture couldn’t be drawn.'))
    image.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(copy.svg)}`
  })
  const scale = Math.min(2, MAX_WIDTH / size.width)
  const canvas = document.createElement('canvas')
  canvas.width = Math.max(1, Math.round(size.width * scale))
  canvas.height = Math.max(1, Math.round(size.height * scale))
  const context = canvas.getContext('2d')
  if (!context) throw new Error('The picture couldn’t be drawn.')
  context.fillStyle = '#ffffff'
  context.fillRect(0, 0, canvas.width, canvas.height)
  context.drawImage(image, 0, 0, canvas.width, canvas.height)
  const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, 'image/png'))
  if (!blob) throw new Error('The picture couldn’t be drawn.')
  const name = copy.name.replace(/[\\/:*?"<>|]+/g, ' ').trim() || 'Picture.png'
  return new File([blob], name, { type: 'image/png' })
}
