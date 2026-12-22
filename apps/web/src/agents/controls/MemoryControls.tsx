import { useChangeControl, useControl } from './ask'
import { Answered } from './ControlPart'
import { KeptText } from './KeptText'
import type { Memory, Personality } from './model'

export function PersonalityControl({ account, name, readOnly }: { account: string; name: string; readOnly: boolean }) {
  const asked = useControl(account, 'personality')
  const change = useChangeControl(account, 'personality', (_now, answer) => answer as Personality)
  return (
    <Answered asked={asked} label="Asking its computer for its personality">
      {(part) =>
        part.tooLong ? (
          <p className="aw-quiet">It’s too long to show here. Change it on the computer.</p>
        ) : (
          <KeptText
            error={change.error}
            hint={`Who ${name} is and how it talks. Used in new conversations.`}
            id={`${account}-personality`}
            label="Personality"
            onReset={() => {
              change.reset()
              void asked.refetch()
            }}
            onSave={(text) => change.mutateAsync({ text, hash: part.hash })}
            readOnly={readOnly}
            rows={10}
            saved={`${name}’s personality saved`}
            saving={change.isPending}
            text={part.text ?? ''}
          />
        )
      }
    </Answered>
  )
}

/** What it wrote down for itself: its own notes, and what it knows about people. */
export function MemoryControl({ account, name, readOnly }: { account: string; name: string; readOnly: boolean }) {
  const asked = useControl(account, 'memory')
  return (
    <Answered asked={asked} label="Asking its computer what it remembers">
      {(memory) => (
        <>
          <OneMemory account={account} label="What it remembers" memory={memory} name={name} onReset={() => void asked.refetch()} readOnly={readOnly} which="notes" />
          <OneMemory account={account} label="What it knows about people" memory={memory} name={name} onReset={() => void asked.refetch()} readOnly={readOnly} which="people" />
        </>
      )}
    </Answered>
  )
}

function OneMemory({
  account,
  label,
  memory,
  name,
  onReset,
  readOnly,
  which,
}: {
  account: string
  label: string
  memory: Memory
  name: string
  onReset: () => void
  readOnly: boolean
  which: keyof Memory
}) {
  const change = useChangeControl(account, 'memory', (_now, answer) => answer as Memory)
  const kept = memory[which]
  return (
    <KeptText
      error={change.error}
      id={`${account}-memory-${which}`}
      label={label}
      limit={kept.limit}
      onReset={() => {
        change.reset()
        onReset()
      }}
      onSave={(text) => change.mutateAsync({ which, text, hash: kept.hash })}
      readOnly={readOnly}
      rows={6}
      saved={`${name}’s memory saved`}
      saving={change.isPending}
      text={kept.text}
    />
  )
}
