import { useLocation } from 'react-router-dom'

import { here, legacyPathOf } from '../app/href'
import { useHomeExperience } from '../experience/layout'
import { rowLabel, sidebarRows } from '../modules/registry'
import { PageTabs } from '../ui'
import { placeLabel, placesFor } from './places'

/**
 * The pages one of the five places holds, as tabs over each of them: Home's
 * inbox, threads and saved things, Tasks' initiatives, Docs' whiteboards,
 * Agents' runs. They are the modules' own registrations (M1.4). A page
 * further in (one conversation, one board) has none.
 */
export function PlaceTabs() {
  const at = legacyPathOf(useLocation().pathname).replace(/\/$/, '')
  const experience = useHomeExperience()
  const place = placesFor(experience).find((candidate) => candidate.holds.test(at))
  if (!place) return null
  const rows = sidebarRows('home', experience).filter((row) => row.path !== place.path && place.holds.test(row.path))
  const tabs = [{ label: place.id === 'tasks' ? placeLabel(place, experience) : place.first, to: place.path }, ...rows.map((row) => ({ label: rowLabel(row, experience), to: row.path }))]
  if (tabs.length < 2 || !tabs.some((tab) => tab.to === at)) return null
  return (
    <div className="aw-placetabs">
      <PageTabs current={at} label={place.label} replace={false} tabs={tabs.map((tab) => ({ id: tab.to, label: tab.label, to: here(tab.to) }))} />
    </div>
  )
}
