/**
 * What a shared forward keeps of a message (AWD-323): its plain text, cut
 * at the same number of characters the server keeps (`left(plain_text,
 * 2000)`, which counts characters, not UTF-16 units). The Forward dialog
 * previews exactly this.
 */
export const SHARED_CHARACTERS = 2_000

/** The text a shared forward keeps, and whether it was cut. */
export function sharedText(plainText: string | null | undefined) {
  const characters = Array.from(plainText ?? '')
  return { text: characters.slice(0, SHARED_CHARACTERS).join(''), cut: characters.length > SHARED_CHARACTERS }
}
