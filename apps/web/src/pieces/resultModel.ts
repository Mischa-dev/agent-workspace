import type { LinkCard } from '../files/LinkAttachments'
import type { FileAttachment } from '../files/model'

const plain = (text: string) => text.replace(/[*_`#>…]/g, '').replace(/\s+/g, ' ').trim()

/**
 * A result's title where the words right above it are `said`: the message
 * that holds it, or its task's title. One that only repeats how those words
 * start would say it twice.
 */
export function titleBeside(title: string, said: string | undefined): string {
  return said !== undefined && plain(said).startsWith(plain(title)) ? 'Ready for you to check' : title
}

/** What a result was handed in with: what was said, its files and its links. */
export type HandedIn = { text: string; files: FileAttachment[]; links: LinkCard[] }

type WireWork = {
  text: string
  files?: ReadonlyArray<{ fileId: string; name: string; contentType: string; size: number; width?: number | null; height?: number | null; media?: FileAttachment['media'] }> | null
  links?: readonly LinkCard[] | null
}

/** The work `request_get` returns with a result, as the file pieces read it. */
export function handedIn(work: WireWork | null | undefined): HandedIn | null {
  if (!work) return null
  return {
    text: work.text,
    files: (work.files ?? []).map((file) => ({
      id: file.fileId,
      name: file.name,
      contentType: file.contentType,
      size: file.size,
      width: file.width ?? null,
      height: file.height ?? null,
      commentId: null,
      preview: null,
      media: file.media ?? null,
      uploadedBy: '',
      createdAt: '',
    })),
    links: [...(work.links ?? [])],
  }
}
