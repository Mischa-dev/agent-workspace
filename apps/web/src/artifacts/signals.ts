// What open artifact frames listen to, apart from the frames themselves so
// the live connection can reach them without loading a viewer: something a
// bundle reads may have changed, so it should ask again.

type Listener = (change: ArtifactSignal) => void

/** Votes or this viewer's state changed on one artifact, or a sheet some bundle reads changed. */
export type ArtifactSignal = { artifactId: string } | { sheetId: string }

const listeners = new Set<Listener>()

export function onArtifactSignal(listener: Listener) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export function signalArtifacts(change: ArtifactSignal) {
  for (const listener of listeners) listener(change)
}
