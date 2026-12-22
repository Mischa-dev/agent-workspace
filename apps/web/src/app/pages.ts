import { lazyPart } from './lazyPart'

// The workspace's own pages, loaded when first shown. The route table
// (`routes.tsx`) says where each one lives; each module's pages come from
// its registration (`<folder>/module.ts`).

export const SettingsArea = lazyPart(() => import('../settings/SettingsArea'))
export const SignInPage = lazyPart(() => import('../auth/SignInPage').then((module) => ({ default: module.SignInPage })))
export const SetupPage = lazyPart(() => import('../setup/SetupPage').then((module) => ({ default: module.SetupPage })))
export const ForgotPasswordPage = lazyPart(() => import('../auth/PasswordResetPages').then((module) => ({ default: module.ForgotPasswordPage })))
export const ResetPasswordPage = lazyPart(() => import('../auth/PasswordResetPages').then((module) => ({ default: module.ResetPasswordPage })))
export const VerifyEmailPage = lazyPart(() => import('../auth/PasswordResetPages').then((module) => ({ default: module.VerifyEmailPage })))
export const JoinPage = lazyPart(() => import('../invitations/JoinPage').then((module) => ({ default: module.JoinPage })))
export const SharedView = lazyPart(() => import('../sharing/SharedView'))
export const HomePage = lazyPart(() => import('../projects/HomePage').then((module) => ({ default: module.HomePage })))
export const OnboardingPage = lazyPart(() => import('../onboarding/OnboardingPage').then((module) => ({ default: module.OnboardingPage })))
export const NotFoundPage = lazyPart(() => import('./NotFoundPage').then((module) => ({ default: module.NotFoundPage })))
export const DesignSystemPage = lazyPart(() => import('../design/DesignSystemPage').then((module) => ({ default: module.DesignSystemPage })))
export const PieceGallery = lazyPart(() => import('../pieces/PieceGallery').then((module) => ({ default: module.PieceGallery })))
// A thing's permanent address (W1.14b): rarely opened, so it loads when it is.
export const ThingRedirect = lazyPart(() => import('./ThingRedirect').then((module) => ({ default: module.ThingRedirect })))
// Docs is every space's, whatever modules are on there: a personal space
// opens on it.
export const DocsPage = lazyPart(() => import('../docs/DocsPage'))
export const AllDocsPage = lazyPart(() => import('../docs/AllDocsPage'))
export const MySpacePage = lazyPart(() => import('../docs/MySpacePage'))
export const TemplatesPage = lazyPart(() => import('../templates/TemplatesPage'))
export const SearchPage = lazyPart(() => import('../memory/SearchPage').then((module) => ({ default: module.SearchPage })))
