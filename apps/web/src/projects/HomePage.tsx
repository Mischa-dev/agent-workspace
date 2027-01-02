import { lazy, Suspense } from 'react'
import { useLocation } from 'react-router-dom'
import homeClaims from 'virtual:modules/slots/home'

import { lazyPart } from '../app/lazyPart'
import { useWorkspace } from '../app/workspace'
import { useAuthenticatedSession } from '../auth/session'
import { useHomeExperience } from '../experience/layout'
import { NotificationDetail } from '../inbox/NotificationDetail'
import { ownerOf } from '../modules/ownership'
import { defaultWorkspace } from '../settings/workspaceChoice'
import { useMobileWidth } from '../shell/mobileNavigation'
import { useShellPage } from '../shell/shellStore'
import { useTheme } from '../theme/themeContext'
import { Banner, Icon, ListSkeleton, PageHeader } from '../ui'
import { firstName, homeGreeting } from './greeting'
import { Handover } from './Handover'
import { HomeProjects } from './HomeProjects'
import { WatchedAnswer } from '../conversations/WatchedAnswer'
import { HomeQueueList } from './HomeQueueList'
import { Capacity, SetupCard, YourTasks } from './HomeSections'
import { useAtWork, useHomeQueue } from './homeQueue'
import { useWorkspaceProjects } from './hooks'
import './home.css'
import '../inbox/inbox.css'
import '../styles/pages.css'

// Home as the conversation list, when only chat is on (C2.40).
const ChatHome = lazy(() => import('./ChatHome'))
const ModulePanelCards = lazy(() => import('../modules/panels/ModulePanelCards'))
// One question at a time, for the looks that choose it.
const HomeDeck = lazyPart(() => import('./HomeDeck'))
// Off unless the layout turns it on.
const DailyBrief = lazyPart(() => import('./DailyBrief'))

/**
 * Home: what needs you, who is working and what came back, each opened and
 * answered right here; beside it, hand something over and see your own day.
 */
export function HomePage() {
  const session = useAuthenticatedSession()
  // The workspace in the address; the person's default only outside one.
  const workspace = useWorkspace() ?? defaultWorkspace(session)
  const experience = useHomeExperience()
  const { query: projects, projects: open } = useWorkspaceProjects()
  const { look } = useTheme()
  const phone = useMobileWidth()
  const queue = useHomeQueue()
  const work = useAtWork()
  const state = useLocation().state as { notice?: unknown } | null
  const notice = typeof state?.notice === 'string' ? state.notice : null
  const firstVisit = projects.isSuccess && open.every((project) => !project.navigation.lastOpenedAt)
  const deck = look.home === 'one'

  // AWD-75: a Home section of a module that's off doesn't show.
  const homeOn = (section: string) => {
    const module = ownerOf(homeClaims, section)
    return !module || experience.moduleOn(module)
  }
  // With projects and tasks off, Home is the conversation list (C2.40).
  const chatOnly = experience.moduleOn('messages') && !experience.moduleOn('projects') && !experience.moduleOn('tasks')
  // On a wide screen the first thing that needs you is already open; a phone shows the list first.
  // With the daily brief on, your day is open instead, because the brief already says where to start.
  const { watching } = queue
  const brief = experience.shows('home.brief') && !chatOnly
  const item = queue.open ?? (queue.untouched && !phone && !firstVisit && !brief ? (queue.needs[0] ?? null) : null)

  useShellPage({ mainClassName: deck ? 'aw-main--page' : 'aw-main--page aw-main--home' })

  const dayBrief = brief ? <DailyBrief queue={queue} waiting={<ListSkeleton label="Loading your daily brief" rows={5} />} /> : null
  // On a phone the list comes before your day, and the brief before both.
  const briefFirst = phone && !deck

  const today = (
    <>
      {notice ? (
        <Banner className="aw-page__banner" tone="success">
          {notice}
        </Banner>
      ) : null}
      {workspace ? <SetupCard organizationId={workspace.id} /> : null}
      {workspace && experience.shows('workspace.app_panels') ? (
        <Suspense fallback={null}>
          <ModulePanelCards experience={experience} workspaceId={workspace.id} />
        </Suspense>
      ) : null}
      {chatOnly ? (
        <Suspense fallback={<ListSkeleton label="Loading your conversations" rows={4} />}>
          <ChatHome />
        </Suspense>
      ) : null}
      {briefFirst ? null : dayBrief}
      {experience.shows('workspace.my_work') ? <YourTasks /> : null}
      {homeOn('recent') ? <HomeProjects /> : null}
      {experience.shows('home.capacity') ? <Capacity /> : null}
    </>
  )
  const greeting = homeGreeting(firstName(session.user.displayName), firstVisit)
  const handover = experience.shows('home.handover') && experience.moduleOn('messages') && experience.moduleOn('agents') ? <Handover /> : null

  if (deck) {
    return (
      <HomeDeck
        greeting={greeting}
        handover={handover}
        queue={queue}
        today={today}
        waiting={<ListSkeleton label="Loading Home" rows={4} />}
        work={experience.shows('home.working_now') ? work : null}
      />
    )
  }

  return (
    <div className="aw-home" data-showing={item || watching ? 'item' : 'today'}>
      {/* Beside an open question, and on a phone where the bar names the place, the greeting is only read out. */}
      {item || watching || phone ? <h1 className="visually-hidden">{greeting}</h1> : null}
      <div className="aw-home__queue">
        {handover}
        {briefFirst ? dayBrief : null}
        <HomeQueueList
          openId={item?.id ?? null}
          queue={queue}
          today={
            <>
              <span className="aw-queue__icon">
                <Icon name="home" size={14} />
              </span>
              <span className="aw-queue__words">
                <strong>Your day</strong>
              </span>
            </>
          }
          work={experience.shows('home.working_now') ? work : null}
        />
      </div>
      <div className="aw-home__pane">
        {watching ? (
          <div className="aw-home__item" key={watching.requestId}>
            <WatchedAnswer answer={watching} back="Home" onBack={queue.close} />
          </div>
        ) : item ? (
          <div className="aw-home__item" key={item.id}>
            <NotificationDetail
              back="Home"
              item={item}
              onAnswered={() => queue.settled(item)}
              onArchive={() => queue.archive(item)}
              onBack={queue.close}
              onOpen={() => {
                if (item.href) window.open(item.href, '_blank', 'noopener,noreferrer')
              }}
              onReplied={() => queue.settled(item)}
              onSnooze={(until) => queue.snooze(item, until)}
              onToggleRead={() => queue.toggleRead(item)}
              onUnsnooze={() => undefined}
              replaceOnOpen={false}
              view="unread"
            />
          </div>
        ) : (
          <div className="aw-home__day">
            {phone ? null : <PageHeader title={greeting} />}
            {today}
          </div>
        )}
      </div>
    </div>
  )
}
