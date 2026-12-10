<script lang="ts">
  import { tick } from 'svelte'
  import type { GenerationQueueDto } from '../api/types'
  import Icon, { type IconName } from '../components/Icon.svelte'
  import { queueBusy } from '../features/settings/generationQueue'
  import Toast from '../components/Toast.svelte'
  import type { TranslationKey } from '../locales/types'
  import { useServices } from './context'
  import DemoBanner from './DemoBanner.svelte'
  import RouteOutlet from './RouteOutlet.svelte'
  import { screenKey, type RouteName } from './routes'

  const { api, i18n, router } = useServices()

  const NAV: { route: RouteName; icon: IconName; label: TranslationKey; matches: RouteName[] }[] = [
    { route: 'home', icon: 'home', label: 'nav.home', matches: ['home', 'deck', 'study', 'summary'] },
    { route: 'browser', icon: 'search', label: 'nav.browser', matches: ['browser', 'card'] },
    { route: 'editor', icon: 'plus', label: 'nav.add', matches: ['editor'] },
    { route: 'grammar', icon: 'book', label: 'nav.grammar', matches: ['grammar'] },
    { route: 'stats', icon: 'chart', label: 'nav.stats', matches: ['stats'] },
    { route: 'settings', icon: 'settings', label: 'nav.settings', matches: ['settings', 'settingsAi', 'settingsQueue', 'settingsPrivacy', 'settingsAbout', 'settingsTransfer', 'settingsBackup', 'settingsAttributions', 'onboarding', 'gallery', 'diagnostics'] },
  ]
  const activeName = $derived(router.current.name)

  // Background AI generation indicator: shown while the queue runs, links to the queue screen.
  // The queue runner signals `notes` when a request starts and ends; a poll covers the rest.
  let generation = $state<GenerationQueueDto | null>(null)
  let checking = false
  async function checkGeneration() {
    if (checking) return
    checking = true
    try {
      generation = await api.getGenerationQueue()
    } catch {
      generation = null
    } finally {
      checking = false
    }
  }
  void checkGeneration()
  $effect(() => api.onCollectionChanged((event) => {
    if (event.scopes.includes('notes')) void checkGeneration()
  }))
  const generating = $derived(queueBusy(generation))
  $effect(() => {
    if (!generating) return
    const timer = setInterval(() => void checkGeneration(), 5_000)
    return () => clearInterval(timer)
  })

  // The bottom nav grows when labels wrap (200% text, long Polish words); content padding and
  // toasts read its real height. The nav's own safe-area padding is excluded — consumers add it;
  // +1 is its border-top.
  // The sidebar layout ignores the value (tokens.css sets --bottom-nav-space to 0 there).
  let navListHeight = $state(0)
  $effect(() => {
    const root = document.documentElement.style
    if (navListHeight > 0) root.setProperty('--bottom-nav-measured', `${navListHeight + 1}px`)
    return () => root.removeProperty('--bottom-nav-measured')
  })

  // Focus and scroll are restored after each navigation so keyboard and screen-reader users land
  // on the new screen's heading instead of the previous position. A navigation that keeps the
  // screen (see `screenKey`, e.g. search text) must not steal focus — on mobile that closes the keyboard.
  let shownScreen: string | null = null
  $effect(() => {
    const key = screenKey(router.current)
    const kind = router.kind
    const sameScreen = key === shownScreen
    shownScreen = key
    if (sameScreen) return
    void tick().then(() => {
      router.restoreScroll()
      if (kind === 'initial') return
      document.querySelector<HTMLElement>('[data-screen-heading]')?.focus({ preventScroll: true })
    })
  })
</script>

<a class="skip" href="#main" onclick={(event) => {
  event.preventDefault()
  document.getElementById('main')?.focus()
}}>{i18n.t('app.skipToContent')}</a>

<DemoBanner />

{#if generating && activeName !== 'settingsQueue'}
  <a class="generating" href="#/settings/ai-queue" aria-label={i18n.t('queue.indicator')} title={i18n.t('queue.indicator')}>
    <Icon name="sparkles" size={20} />
  </a>
{/if}

<div class="layout">
  <nav class="nav" aria-label={i18n.t('nav.primary')}>
    <ul bind:offsetHeight={navListHeight}>
      {#each NAV as item (item.route)}
        {@const current = item.matches.includes(activeName as RouteName)}
        <li>
          <a href={`#/${item.route}`} class="nav-link" aria-current={current ? 'page' : undefined}>
            <Icon name={item.icon} size={24} />
            <span>{i18n.t(item.label)}</span>
          </a>
        </li>
      {/each}
    </ul>
  </nav>

  <main id="main" tabindex="-1">
    <RouteOutlet />
  </main>
</div>

<Toast />

<style>
  .skip {
    position: absolute;
    inset-inline-start: var(--space-2);
    top: -10rem;
    z-index: 100;
    padding: var(--space-2) var(--space-4);
    border-radius: var(--radius-sm);
    background: var(--color-primary);
    color: var(--color-on-primary);
  }

  .skip:focus {
    top: var(--space-2);
  }

  .generating {
    position: fixed;
    top: calc(env(safe-area-inset-top) + var(--space-2));
    inset-inline-end: calc(env(safe-area-inset-right) + var(--space-2));
    z-index: 45;
    display: grid;
    place-items: center;
    width: var(--touch-target);
    height: var(--touch-target);
    border: 1px solid var(--color-border);
    border-radius: 50%;
    background: var(--color-surface);
    color: var(--color-primary);
    box-shadow: 0 2px 8px rgb(0 0 0 / 0.15);
    animation: generating-pulse 1.6s ease-in-out infinite;
  }

  @keyframes generating-pulse {
    50% {
      color: var(--color-text-muted);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .generating {
      animation: none;
    }
  }

  main {
    width: min(100%, var(--content-width));
    margin-inline: auto;
    padding: var(--space-4);
    padding-bottom: calc(var(--bottom-nav-space) + var(--space-6) + env(safe-area-inset-bottom));
    padding-inline: max(var(--space-4), env(safe-area-inset-left)) max(var(--space-4), env(safe-area-inset-right));
  }

  .nav {
    position: fixed;
    inset-inline: 0;
    bottom: 0;
    z-index: 40;
    border-top: 1px solid var(--color-border);
    background: var(--color-surface);
    padding-bottom: env(safe-area-inset-bottom);
  }

  .nav ul {
    display: grid;
    /* minmax(0, …): columns never grow past the screen, even when a label cannot shrink further. */
    /* One row whatever the number of tabs: a fixed column count wrapped the sixth tab (Grammar). */
    grid-auto-flow: column;
    grid-auto-columns: minmax(0, 1fr);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .nav-link {
    display: grid;
    justify-items: center;
    gap: 0.125rem;
    min-height: var(--bottom-nav-height);
    /* Six tabs on a 384 px phone leave 64 px a tab: "Ustawienia" and "Gramatyka" fit unbroken only
       with narrow side padding and a slightly smaller label (still rem-based, so it scales with
       the text size setting). */
    padding: var(--space-2) 0.125rem;
    color: var(--color-text-muted);
    font-size: calc(var(--text-xs) * 0.92);
    text-align: center;
    text-decoration: none;
    /* At 200% text a label is wider than its sixth of a phone screen: break at a syllable with a
       hyphen (dictionary of the `lang` language) before falling back to an arbitrary break.
       Needs OS hyphenation data (Android, iOS); desktop Windows engines fall back. */
    -webkit-hyphens: auto;
    hyphens: auto;
  }

  .nav-link[aria-current='page'] {
    color: var(--color-primary);
    font-weight: var(--weight-bold);
  }

  /* Sidebar on tablets and the development desktop window. */
  @media (min-width: 52rem) {
    .layout {
      display: grid;
      grid-template-columns: var(--sidebar-width) minmax(0, 1fr);
      min-height: 100dvh;
    }

    .nav {
      position: sticky;
      top: 0;
      height: 100dvh;
      border-top: 0;
      border-inline-end: 1px solid var(--color-border);
      padding: var(--space-4) var(--space-2);
    }

    .nav ul {
      grid-auto-flow: row;
      grid-template-columns: 1fr;
      gap: var(--space-1);
    }

    .nav-link {
      grid-template-columns: auto 1fr;
      justify-items: start;
      align-items: center;
      gap: var(--space-3);
      min-height: var(--touch-target);
      padding: var(--space-2) var(--space-3);
      border-radius: var(--radius-md);
      font-size: var(--text-md);
    }

    .nav-link[aria-current='page'] {
      background: var(--color-primary-soft);
    }

    main {
      padding-bottom: var(--space-6);
    }
  }
</style>
