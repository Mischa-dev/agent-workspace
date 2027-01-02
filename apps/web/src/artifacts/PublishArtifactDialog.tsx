import { useQueryClient } from '@tanstack/react-query'
import { useState, type FormEvent } from 'react'

import type { ArtifactPublishOutput, ArtifactView } from '../api/generated/operations'
import { callOp, invalidateOps } from '../api/ops'
import { Banner, Button, Dialog, TextField, describeError } from '../ui'

/**
 * Puts one design on a pull request, where whoever reads the repository can
 * open it. Then it says where it is and what of it won't work there.
 */
export function PublishArtifactDialog({ address, artifact, onClose, revision }: { address?: string; artifact: ArtifactView; onClose: () => void; revision: number }) {
  const [pullRequest, setPullRequest] = useState(address ?? '')
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState<string | null>(null)
  const [done, setDone] = useState<ArtifactPublishOutput | null>(null)
  const client = useQueryClient()
  const publish = async (event: FormEvent) => {
    event.preventDefault()
    setBusy(true)
    setFailed(null)
    try {
      setDone(await callOp('artifact_publish', { artifactId: artifact.id, pullRequest: pullRequest.trim(), revision }))
      await invalidateOps(client, ['artifact_get'])
    } catch (error) {
      setFailed(describeError(error).message)
    } finally {
      setBusy(false)
    }
  }
  if (done) {
    return (
      <Dialog
        footer={
          <Button onClick={onClose} variant="primary">
            Done
          </Button>
        }
        onClose={onClose}
        open
        title="On the pull request"
      >
        <p className="aw-artifact__note">
          <a href={done.url} rel="noreferrer" target="_blank">
            Open design {done.revision} there
          </a>
        </p>
        {done.warnings.map((warning) => (
          <Banner key={warning} tone="warning">
            {warning}
          </Banner>
        ))}
      </Dialog>
    )
  }
  return (
    <Dialog
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button busy={busy} disabled={!pullRequest.trim()} type="submit" variant="primary">
            Put it there
          </Button>
        </>
      }
      onClose={onClose}
      onSubmit={(event) => void publish(event)}
      open
      title={`Put ${artifact.title} on a pull request`}
    >
      {failed ? <Banner tone="danger">{failed}</Banner> : null}
      <TextField
        autoFocus
        hint={`Everyone who can read the repository will be able to read design ${revision}. It’s a copy: later designs go there when you do this again.`}
        label="Link to the pull request"
        maxLength={2048}
        onChange={(event) => setPullRequest(event.target.value)}
        required
        value={pullRequest}
      />
    </Dialog>
  )
}
