import { useId, useState } from 'react'

import { ActivityRow, Button } from '../ui'
import type { RunStep } from './api'
import { stepView } from './runModel'

/** The run's steps in order: commands, file changes, notes, tools, approvals and tests. */
export function RunSteps({ hidden, steps }: { hidden: number; steps: RunStep[] }) {
  if (steps.length === 0) return <p className="aw-runs__quiet">The run hasn’t done anything yet.</p>
  return (
    <>
      {hidden > 0 ? (
        <p className="aw-runs__quiet">
          Showing the latest {steps.length.toLocaleString()} steps. {hidden === 1 ? 'One earlier step is hidden.' : `${hidden.toLocaleString()} earlier steps are hidden.`}
        </p>
      ) : null}
      <ol className="aw-runsteps">
        {steps.map((step) => (
          <StepItem key={step.id} step={step} />
        ))}
      </ol>
    </>
  )
}

function StepItem({ step }: { step: RunStep }) {
  const view = stepView(step)
  const payload = step.payload ?? {}
  return (
    <li>
      <ActivityRow
        createdAt={step.createdAt}
        evidence={<StepEvidence step={step} title={view.title} />}
        icon={view.icon}
        tone={view.tone}
      >
        {payload.command ? <code>{view.title}</code> : view.title}
      </ActivityRow>
    </li>
  )
}

function StepEvidence({ step, title }: { step: RunStep; title: string }) {
  const payload = step.payload ?? {}
  const exitCode = typeof payload.exitCode === 'number' ? payload.exitCode : null
  return (
    <>
      {exitCode !== null ? (
        <p className={exitCode === 0 ? 'aw-runsteps__meta' : 'aw-runsteps__failure'}>{exitCode === 0 ? 'Succeeded' : `Failed with exit code ${exitCode}`}</p>
      ) : null}
      {payload.tests ? (
        <p className="aw-runsteps__meta">
          {payload.tests.passed ?? 0} passed, {payload.tests.failed ?? 0} failed, {payload.tests.skipped ?? 0} skipped
        </p>
      ) : null}
      {payload.files?.length ? (
        <ul className="aw-runsteps__files">
          {payload.files.map((file) => (
            <li key={`${file.change ?? ''}${file.path}`}>
              <code>{file.path}</code>
              {file.change ? <span className="aw-runsteps__meta"> {file.change}</span> : null}
            </li>
          ))}
        </ul>
      ) : null}
      {payload.text && payload.text !== title ? <p className="aw-runsteps__text">{payload.text}</p> : null}
      {payload.output ? <StepOutput output={payload.output} truncated={payload.truncated === true} /> : null}
    </>
  )
}

function StepOutput({ output, truncated }: { output: string; truncated: boolean }) {
  const [open, setOpen] = useState(false)
  const id = useId()
  const lines = output.replace(/\n$/, '').split('\n').length
  return (
    <div className="aw-runsteps__output">
      <Button aria-controls={id} aria-expanded={open} icon={open ? 'chevron-down' : 'chevron-right'} onClick={() => setOpen(!open)} size="sm" variant="ghost">
        {open ? 'Hide output' : `Show output (${lines} ${lines === 1 ? 'line' : 'lines'})`}
      </Button>
      <div hidden={!open} id={id}>
        {open ? <pre aria-label="Command output" className="aw-runs__pre" role="region" tabIndex={0}>{output}</pre> : null}
      </div>
      {truncated ? <p className="aw-runsteps__meta">The output was cut short.</p> : null}
    </div>
  )
}
