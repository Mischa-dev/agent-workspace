import { Download, Printer } from 'lucide-react'

import type { MenuEntry } from '../ui'
import { pageExportHref } from './api'

/** Menu entries that download a page as Markdown, a Word document or a PDF, or print it. */
export function pageDownloadItems(pageId: string): MenuEntry[] {
  const download = (format: 'markdown' | 'docx' | 'pdf') => {
    const link = document.createElement('a')
    link.href = pageExportHref(pageId, format)
    link.download = ''
    link.rel = 'noopener'
    document.body.append(link)
    link.click()
    link.remove()
  }
  return [
    { heading: 'Download' },
    { label: 'Markdown (.md)', icon: Download, onSelect: () => download('markdown') },
    { label: 'Word document (.docx)', icon: Download, onSelect: () => download('docx') },
    { label: 'PDF (.pdf)', icon: Download, onSelect: () => download('pdf') },
    { label: 'Print…', icon: Printer, onSelect: () => window.print() },
  ]
}
