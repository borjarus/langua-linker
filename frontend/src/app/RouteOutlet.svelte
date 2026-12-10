<script lang="ts">
  import BrowserScreen from '../features/browser/BrowserScreen.svelte'
  import CardScreen from '../features/card/CardScreen.svelte'
  import DeckScreen from '../features/deck/DeckScreen.svelte'
  import OptimizerScreen from '../features/deck/OptimizerScreen.svelte'
  import EditorScreen from '../features/editor/EditorScreen.svelte'
  import GrammarScreen from '../features/grammar/GrammarScreen.svelte'
  import HomeScreen from '../features/home/HomeScreen.svelte'
  import NotFoundScreen from '../features/NotFoundScreen.svelte'
  import OnboardingScreen from '../features/onboarding/OnboardingScreen.svelte'
  import AboutScreen from '../features/settings/AboutScreen.svelte'
  import AiSettingsScreen from '../features/settings/AiSettingsScreen.svelte'
  import AttributionsScreen from '../features/settings/AttributionsScreen.svelte'
  import BackupScreen from '../features/settings/BackupScreen.svelte'
  import GenerationQueueScreen from '../features/settings/GenerationQueueScreen.svelte'
  import PrivacyScreen from '../features/settings/PrivacyScreen.svelte'
  import SettingsScreen from '../features/settings/SettingsScreen.svelte'
  import TransferScreen from '../features/settings/TransferScreen.svelte'
  import Skeleton from '../components/Skeleton.svelte'
  import StatsScreen from '../features/stats/StatsScreen.svelte'
  import StudyScreen from '../features/study/StudyScreen.svelte'
  import SummaryScreen from '../features/summary/SummaryScreen.svelte'
  import { useServices } from './context'
  import { screenKey } from './routes'

  const { router } = useServices()
  /** Statically false in beta/release builds, so the gallery and diagnostics chunks are not emitted. */
  const GALLERY_ENABLED = import.meta.env.VITE_APP_PROFILE !== 'release' && import.meta.env.VITE_APP_PROFILE !== 'beta'
  const route = $derived(router.current)
  // Each navigation to another screen remounts it, so per-screen state and subscriptions start clean.
  const routeKey = $derived(screenKey(route))
</script>

{#key routeKey}
  {#if route.name === 'home'}
    <HomeScreen />
  {:else if route.name === 'deck'}
    <DeckScreen id={route.params.id} />
  {:else if route.name === 'optimizer'}
    <OptimizerScreen id={route.params.id} />
  {:else if route.name === 'study'}
    <StudyScreen deckId={route.params.deckId} sessionId={route.query.session ?? null} />
  {:else if route.name === 'summary'}
    <SummaryScreen sessionId={route.params.sessionId} />
  {:else if route.name === 'card'}
    <CardScreen id={route.params.id} />
  {:else if route.name === 'editor'}
    <EditorScreen deckId={route.query.deckId ?? null} cardId={route.query.cardId ?? null} />
  {:else if route.name === 'browser'}
    <BrowserScreen query={route.query.q ?? ''} deckId={route.query.deck ?? null} />
  {:else if route.name === 'stats'}
    <StatsScreen />
  {:else if route.name === 'grammar'}
    <GrammarScreen deckId={route.query.deck ?? null} />
  {:else if route.name === 'settings'}
    <SettingsScreen />
  {:else if route.name === 'settingsAi'}
    <AiSettingsScreen />
  {:else if route.name === 'settingsQueue'}
    <GenerationQueueScreen />
  {:else if route.name === 'settingsPrivacy'}
    <PrivacyScreen />
  {:else if route.name === 'settingsAbout'}
    <AboutScreen />
  {:else if route.name === 'settingsTransfer'}
    <TransferScreen />
  {:else if route.name === 'settingsBackup'}
    <BackupScreen />
  {:else if route.name === 'settingsAttributions'}
    <AttributionsScreen />
  {:else if route.name === 'onboarding'}
    <OnboardingScreen from={route.query.from ?? null} />
  {:else if route.name === 'gallery' && GALLERY_ENABLED}
    {#await import('../features/gallery/GalleryScreen.svelte')}
      <Skeleton lines={8} />
    {:then gallery}
      <gallery.default />
    {/await}
  {:else if route.name === 'diagnostics' && GALLERY_ENABLED}
    {#await import('../features/diagnostics/DiagnosticsScreen.svelte')}
      <Skeleton lines={4} />
    {:then diagnostics}
      <diagnostics.default />
    {/await}
  {:else}
    <NotFoundScreen path={route.path} />
  {/if}
{/key}
