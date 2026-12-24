import { useRef, useState, type RefObject } from 'react'
import { createPortal } from 'react-dom'

import { toastError } from '../app/mutations'
import BackCloses from '../shell/BackCloses'
import { Icon, IconButton, showToast, type IconGlyph } from '../ui'
import { useModalFocus } from '../ui/useModalFocus'
import {
  fileContentUrl,
  fileThumbnailUrl,
  formatBytes,
  hideLinkPreview,
  isInlineImage,
  linkPreviewImageUrl,
  type FileAttachment,
  type LinkPreview,
} from './api'
import './files.css'
import { FileName } from './FileName'
import { Download, FileGlyph, FileMusic, FilePlay, FileText, ImageGlyph } from './icons'
import '../styles/pages.css'

function fileIcon(file: FileAttachment): IconGlyph {
  if (file.contentType.startsWith('image/')) return ImageGlyph
  if (file.media === 'video') return FilePlay
  if (file.media === 'audio') return FileMusic
  if (file.contentType.startsWith('text/') || /json|yaml|toml|markdown|csv/.test(file.contentType)) return FileText
  return FileGlyph
}

/** A picture's box: its own shape, never more than 360 by 280 pixels. */
function thumbnailSize(file: FileAttachment, single: boolean) {
  const maxWidth = single ? 360 : 160
  const maxHeight = single ? 280 : 160
  const width = file.width ?? maxWidth
  const height = file.height ?? maxHeight
  const scale = Math.min(1, maxWidth / width, maxHeight / height)
  return { width: Math.max(48, Math.round(width * scale)), height: Math.max(48, Math.round(height * scale)) }
}

/** A message's or comment's files: pictures as thumbnails that open full size, video and audio as players, anything else as a card to download. */
export function Attachments({ files, onRemove }: { files: FileAttachment[]; onRemove?: (file: FileAttachment) => void }) {
  const [openId, setOpenId] = useState<string | null>(null)
  const opener = useRef<HTMLButtonElement>(null)
  if (files.length === 0) return null
  const images = files.filter(isInlineImage)
  const open = images.find((file) => file.id === openId)
  const others = files.filter((file) => !isInlineImage(file))
  return (
    <div className="aw-files">
      {images.length ? (
        <div className={images.length === 1 ? 'aw-files__images is-single' : 'aw-files__images'}>
          {images.map((file) => {
            const size = thumbnailSize(file, images.length === 1)
            return (
              <div className="aw-files__image-wrap" key={file.id}>
                <button
                  aria-label={`Open ${file.name}`}
                  className="aw-files__image"
                  onClick={(event) => {
                    opener.current = event.currentTarget
                    setOpenId(file.id)
                  }}
                  style={{ width: size.width, aspectRatio: `${size.width} / ${size.height}` }}
                  type="button"
                >
                  <img alt={file.name} decoding="async" height={size.height} loading="lazy" src={fileThumbnailUrl(file.id)} width={size.width} />
                </button>
                {onRemove ? (
                  <IconButton className="aw-files__remove" icon="trash" label={`Remove ${file.name}`} onClick={() => onRemove(file)} size="sm" />
                ) : null}
              </div>
            )
          })}
        </div>
      ) : null}
      {others.map((file) =>
        file.media ? (
          <MediaFile file={file} key={file.id} onRemove={onRemove} />
        ) : (
          <FileCard file={file} key={file.id} onRemove={onRemove} />
        ),
      )}
      {open ? <ImageViewer file={open} images={images} onClose={() => setOpenId(null)} onShow={setOpenId} opener={opener} /> : null}
    </div>
  )
}

/** A file to download: its name, size, and the start of it for text. */
function FileCard({ file, note, onRemove }: { file: FileAttachment; note?: string; onRemove?: (file: FileAttachment) => void }) {
  return (
        <div className="aw-file">
          <a
            aria-label={`Download ${file.name}`}
            className="aw-file__main"
            download={file.name}
            href={fileContentUrl(file.id, true)}
            title={`Download ${file.name}`}
          >
            <span aria-hidden="true" className="aw-file__icon">
              <Icon name={fileIcon(file)} size={20} />
            </span>
            <span className="aw-file__text">
              <FileName name={file.name} />
              <span className="aw-file__meta">{note ? `${formatBytes(file.size)} · ${note}` : formatBytes(file.size)}</span>
            </span>
            <Icon name={Download} />
          </a>
          {onRemove ? <IconButton icon="trash" label={`Remove ${file.name}`} onClick={() => onRemove(file)} size="sm" /> : null}
          {file.preview ? <pre className="aw-file__preview">{file.preview}</pre> : null}
        </div>
  )
}

/**
 * A video or a recording, played in place with the browser's own controls,
 * and its name and size under it to download it. One the browser can't
 * play (a codec it lacks, or a file that won't load) turns back into the
 * download card, saying why.
 */
function MediaFile({ file, onRemove }: { file: FileAttachment; onRemove?: (file: FileAttachment) => void }) {
  const [failed, setFailed] = useState(false)
  const [shape, setShape] = useState<string | null>(null)
  if (failed) {
    return <FileCard file={file} note={file.media === 'video' ? 'Can’t play here, download to watch' : 'Can’t play here, download to listen'} onRemove={onRemove} />
  }
  const fail = () => setFailed(true)
  return (
    <div className={file.media === 'video' ? 'aw-file aw-file--media is-video' : 'aw-file aw-file--media is-audio'} data-part="file-player">
      {file.media === 'video' ? (
        <video
          aria-label={file.name}
          className="aw-file__player"
          controls
          onError={fail}
          onLoadedMetadata={(event) => {
            const { videoWidth, videoHeight } = event.currentTarget
            if (videoWidth > 0 && videoHeight > 0) setShape(`${videoWidth} / ${videoHeight}`)
          }}
          playsInline
          preload="metadata"
          src={fileContentUrl(file.id)}
          style={shape ? { aspectRatio: shape } : undefined}
        />
      ) : (
        <audio aria-label={file.name} className="aw-file__player" controls onError={fail} preload="metadata" src={fileContentUrl(file.id)} />
      )}
      <div className="aw-file__row">
        <a
          aria-label={`Download ${file.name}`}
          className="aw-file__main"
          download={file.name}
          href={fileContentUrl(file.id, true)}
          title={`Download ${file.name}`}
        >
          <span className="aw-file__text">
            <FileName name={file.name} />
            <span className="aw-file__meta">{formatBytes(file.size)}</span>
          </span>
          <Icon name={Download} />
        </a>
        {onRemove ? <IconButton icon="trash" label={`Remove ${file.name}`} onClick={() => onRemove(file)} size="sm" /> : null}
      </div>
    </div>
  )
}

/** A picture full size over the page. Arrow keys move between a message's pictures; Escape or a tap outside closes it. */
function ImageViewer({
  file,
  images,
  onClose,
  onShow,
  opener,
}: {
  file: FileAttachment
  images: FileAttachment[]
  onClose: () => void
  onShow: (fileId: string) => void
  opener: RefObject<HTMLButtonElement | null>
}) {
  const panel = useModalFocus({ open: true, onClose, returnFocus: opener })
  const index = images.findIndex((image) => image.id === file.id)
  const step = (by: number) => {
    const next = images[(index + by + images.length) % images.length]
    if (next) onShow(next.id)
  }
  return createPortal(
    <div
      aria-label={file.name}
      aria-modal="true"
      className="aw-viewer"
      data-focus-layer=""
      onClick={onClose}
      onKeyDown={(event) => {
        if (event.defaultPrevented || event.nativeEvent.isComposing || event.metaKey || event.ctrlKey || event.altKey) return
        if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return
        event.preventDefault()
        event.stopPropagation()
        step(event.key === 'ArrowRight' ? 1 : -1)
      }}
      ref={panel}
      role="dialog"
      tabIndex={-1}
    >
      <BackCloses alsoOnDesktop close={onClose} open />
      <div className="aw-viewer__bar" onClick={(event) => event.stopPropagation()}>
        <span aria-live="polite" className="aw-viewer__name">{file.name}</span>
        <span className="aw-viewer__meta">
          {file.width && file.height ? `${file.width} × ${file.height} · ` : ''}
          {formatBytes(file.size)}
        </span>
        <a aria-label={`Download ${file.name}`} className="aw-iconbtn" download={file.name} href={fileContentUrl(file.id, true)}>
          <Icon name={Download} />
        </a>
        <button aria-label="Close" className="aw-iconbtn" data-autofocus onClick={onClose} type="button">
          <Icon name="x" />
        </button>
      </div>
      <img
        alt={file.name}
        className="aw-viewer__image"
        onClick={(event) => event.stopPropagation()}
        src={fileContentUrl(file.id)}
      />
      {images.length > 1 ? (
        <>
          <button
            aria-label="Previous picture"
            className="aw-viewer__step is-previous"
            onClick={(event) => {
              event.stopPropagation()
              step(-1)
            }}
            type="button"
          >
            <Icon name="arrow-left" size={20} />
          </button>
          <button
            aria-label="Next picture"
            className="aw-viewer__step is-next"
            onClick={(event) => {
              event.stopPropagation()
              step(1)
            }}
            type="button"
          >
            <Icon name="arrow-left" size={20} />
          </button>
        </>
      ) : null}
    </div>,
    document.body,
  )
}

function hostOf(url: string) {
  try {
    return new URL(url).hostname.replace(/^www\./, '')
  } catch {
    return url
  }
}

/** A link into this app: every page of it describes itself the same way, and a thing has a card of its own. */
function ours(url: string) {
  try {
    return new URL(url).origin === window.location.origin
  } catch {
    return false
  }
}

/** How long Undo is offered before a hidden preview is hidden for everyone; the toast stays as long. */
const HIDE_DELAY = 8_000

/**
 * Hides waiting for their Undo to pass, by preview. Outside the component, so
 * moving to another conversation meanwhile still sends them.
 */
const pendingHides = new Map<string, number>()

/** Cards for the pages a message links to. The author can hide one; it stays hidden for everyone. */
export function LinkPreviews({
  conversationId,
  messageId,
  canHide,
  previews,
}: {
  conversationId?: string
  messageId: string
  canHide: boolean
  previews: LinkPreview[]
}) {
  const [hidden, setHidden] = useState<string[]>([])
  const shown = previews.filter((preview) => !hidden.includes(preview.id) && !pendingHides.has(preview.id) && !ours(preview.url))
  const show = (previewId: string) => setHidden((current) => current.filter((id) => id !== previewId))
  // Hidden here at once; for everyone once Undo has passed, since there's no
  // bringing a preview back after that.
  const hide = (preview: LinkPreview) => {
    if (!conversationId) return
    setHidden((current) => [...current, preview.id])
    window.clearTimeout(pendingHides.get(preview.id))
    pendingHides.set(
      preview.id,
      window.setTimeout(() => {
        pendingHides.delete(preview.id)
        hideLinkPreview({ messageId, url: preview.url }).catch((reason: unknown) => {
          show(preview.id)
          toastError('The preview wasn’t removed', reason)
        })
      }, HIDE_DELAY),
    )
    showToast({
      duration: HIDE_DELAY,
      title: 'Preview removed',
      tone: 'success',
      onUndo: () => {
        window.clearTimeout(pendingHides.get(preview.id))
        pendingHides.delete(preview.id)
        show(preview.id)
      },
    })
  }
  if (shown.length === 0) return null
  return (
    <div className="aw-previews">
      {shown.map((preview) => (
        <div className="aw-preview" key={preview.id}>
          <a className="aw-preview__link" href={preview.url} rel="noreferrer noopener" target="_blank">
            <span className="aw-preview__site">{preview.siteName ?? hostOf(preview.url)}</span>
            <span className="aw-preview__title">{preview.title}</span>
            {preview.description ? <span className="aw-preview__desc">{preview.description}</span> : null}
            {preview.imageWidth && preview.imageHeight ? (
              <img
                alt=""
                className="aw-preview__image"
                decoding="async"
                height={preview.imageHeight}
                loading="lazy"
                src={linkPreviewImageUrl(preview.id)}
                width={preview.imageWidth}
              />
            ) : null}
          </a>
          {canHide && conversationId ? (
            <IconButton className="aw-preview__hide" icon="x" label="Remove preview" onClick={() => hide(preview)} size="sm" />
          ) : null}
        </div>
      ))}
    </div>
  )
}
