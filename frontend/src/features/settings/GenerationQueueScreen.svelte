<script lang="ts">
  import { toErrorDto } from '../../api/errors'
  import type { ErrorDto, GenerationQueueAction, PermissionState, GenerationQueueDto, GenerationQueueItemDto, GenerationQueueStatus } from '../../api/types'
  import { useServices } from '../../app/context'
  import { href } from '../../app/routes'
  import Chip, { type ChipTone } from '../../components/Chip.svelte'
  import ErrorState from '../../components/ErrorState.svelte'
  import Icon from '../../components/Icon.svelte'
  import RichText from '../../components/RichText.svelte'
  import Skeleton from '../../components/Skeleton.svelte'
  import { newOperationId } from '../../services/operationId'
  import Screen from '../shared/Screen.svelte'
  import { isOpen, isWaiting, splitQueue } from './generationQueue'

  const { api, i18n, toasts } = useServices()
  const ids = $props.id()

  /** While something runs the screen also refreshes on its own (events cover the rest). */
  const POLL_MS = 3_000

  let queue = $state<GenerationQueueDto | null>(null)
  let loadError = $state<ErrorDto | null>(null)
  let loading = $state(false)
  /** Request (or `queue`) an action is running for; buttons wait for it. */
  let busy = $state<string | null>(null)
  /** On a phone that never answered, the status-bar indicator needs the notification permission. */
  let notifications = $state<PermissionState | null>(null)
  let requesting = $state(false)

  const parts = $derived(queue ? splitQueue(queue.items) : { open: [], finished: [] })
  const waitingCount = $derived(parts.open.filter((item) => isWaiting(item.status)).length)

  async function load() {
    if (loading) return
    loading = true
    try {
      queue = await api.getGenerationQueue()
      loadError = null
    } catch (caught) {
      loadError = toErrorDto(caught)
    } finally {
      loading = false
    }
  }
  void load()
  void api.getSettings().then(
    (settings) => (notifications = settings.notifications),
    () => {},
  )

  async function allowNotifications() {
    if (requesting) return
    requesting = true
    try {
      notifications = (await api.requestNotificationPermission({ operationId: newOperationId() })).notifications
    } catch (caught) {
      toasts.show(i18n.tDynamic(toErrorDto(caught).messageKey, 'errors.INTERNAL'), 'error')
    } finally {
      requesting = false
    }
  }

  $effect(() => api.onCollectionChanged((event) => {
    if (event.scopes.includes('notes')) void load()
  }))
  $effect(() => api.onJobEvent((event) => {
    if (event.kind === 'llm') void load()
  }))
  $effect(() => {
    if (!queue || queue.paused || !queue.items.some((item) => isOpen(item.status))) return
    const timer = setInterval(() => void load(), POLL_MS)
    return () => clearInterval(timer)
  })

  async function act(action: GenerationQueueAction, item: GenerationQueueItemDto | null = null) {
    if (busy) return
    busy = item?.requestId ?? 'queue'
    try {
      queue = await api.updateGenerationQueue({ operationId: newOperationId(), action, requestId: item?.requestId ?? null })
    } catch (caught) {
      const error = toErrorDto(caught)
      toasts.show(i18n.tDynamic(error.messageKey, 'errors.INTERNAL'), 'error')
      void load()
    } finally {
      busy = null
    }
  }

  const TONES: Record<GenerationQueueStatus, ChipTone> = {
    running: 'primary',
    waiting: 'neutral',
    offlineQueued: 'warning',
    failed: 'error',
    blocked: 'error',
    done: 'success',
    cancelled: 'neutral',
  }

  const updated = (item: GenerationQueueItemDto) => i18n.formatDate(item.updatedAt, { timeStyle: 'short', dateStyle: 'short' })
</script>

{#snippet itemRow(item: GenerationQueueItemDto, waitingItems: GenerationQueueItemDto[])}
  {@const position = waitingItems.indexOf(item)}
  {@const disabled = busy !== null}
  <li class="item surface" aria-busy={busy === item.requestId}>
    <div class="head">
      <svelte:element
        this={item.cardId ? 'a' : 'div'}
        class="text"
        href={item.cardId ? href({ name: 'card', params: { id: item.cardId } }) : undefined}
        title={item.cardId ? i18n.t('queue.openCard') : undefined}
      >
        <strong class="front">{#if item.front}<RichText text={item.front} />{:else}—{/if}</strong>
        <span class="meta muted">
          {item.deckName}{item.deckName ? ' · ' : ''}{i18n.t(item.extended ? 'queue.extended' : 'queue.basic')}
        </span>
      </svelte:element>
      <Chip label={i18n.t(`queue.status.${item.status}`)} tone={TONES[item.status]} icon={item.status === 'running' ? 'sparkles' : item.status === 'offlineQueued' ? 'offline' : undefined} />
    </div>
    {#if item.status === 'running'}
      <div class="progress" role="progressbar" aria-label={i18n.t('queue.status.running')}><span></span></div>
    {/if}
    {#if item.error}
      <p class="error row"><Icon name="alert" size={16} />{i18n.tDynamic(item.error.messageKey, 'errors.INTERNAL')}</p>
    {/if}
    {#if !isOpen(item.status)}
      <p class="muted small">{updated(item)}{item.attempts > 0 ? ` · ${i18n.t('queue.attempts', { count: item.attempts })}` : ''}</p>
    {/if}
    <div class="actions row">
      {#if isWaiting(item.status)}
        <button type="button" class="btn btn-ghost btn-icon" aria-label={i18n.t('queue.action.top')} title={i18n.t('queue.action.top')} disabled={disabled || position <= 0} onclick={() => act('moveTop', item)}>
          <Icon name="moveTop" />
        </button>
        <button type="button" class="btn btn-ghost btn-icon" aria-label={i18n.t('queue.action.up')} title={i18n.t('queue.action.up')} disabled={disabled || position <= 0} onclick={() => act('moveUp', item)}>
          <Icon name="chevronUp" />
        </button>
        <button type="button" class="btn btn-ghost btn-icon" aria-label={i18n.t('queue.action.down')} title={i18n.t('queue.action.down')} disabled={disabled || position < 0 || position >= waitingItems.length - 1} onclick={() => act('moveDown', item)}>
          <Icon name="chevronDown" />
        </button>
      {/if}
      {#if item.status === 'failed' || item.status === 'blocked' || item.status === 'cancelled'}
        <button type="button" class="btn btn-secondary" {disabled} onclick={() => act('retry', item)}>
          <Icon name="refresh" size={18} />{i18n.t('queue.action.retry')}
        </button>
      {/if}
      {#if item.status === 'done'}
        <button type="button" class="btn btn-secondary" {disabled} onclick={() => act('regenerate', item)}>
          <Icon name="sparkles" size={18} />{i18n.t('queue.action.regenerate')}
        </button>
      {/if}
      {#if item.status !== 'done' && item.status !== 'cancelled'}
        <button type="button" class="btn btn-ghost" {disabled} onclick={() => act('cancel', item)}>
          <Icon name="close" size={18} />{i18n.t('queue.action.cancel')}
        </button>
      {/if}
    </div>
  </li>
{/snippet}

<Screen title={i18n.t('routes.settingsQueue')} back>
  {#snippet actions()}
    <button type="button" class="btn btn-ghost btn-icon" aria-label={i18n.t('queue.refresh')} title={i18n.t('queue.refresh')} disabled={loading} onclick={() => void load()}>
      <Icon name="refresh" />
    </button>
  {/snippet}

  {#if loadError && !queue}
    <ErrorState error={loadError} onretry={() => void load()} />
  {:else if !queue}
    <Skeleton lines={5} />
  {:else}
    {#if notifications === 'prompt'}
      <section class="surface row notify">
        <Icon name="info" />
        <p>{i18n.t('queue.notifyHint')}</p>
        <button type="button" class="btn btn-secondary" disabled={requesting} onclick={() => void allowNotifications()}>{i18n.t('queue.notifyAllow')}</button>
      </section>
    {/if}
    <section class="surface stack summary" aria-labelledby="{ids}-state">
      <p class="muted">{i18n.t('queue.intro')}</p>
      <div class="row state">
        <h2 id="{ids}-state" class="row">
          {#if queue.paused}
            <Icon name="pause" />{i18n.t('queue.paused')}
          {:else if queue.running}
            <span class="spin"><Icon name="sparkles" /></span>{i18n.t('queue.running')}
          {:else}
            <Icon name="check" />{i18n.t('queue.idle')}
          {/if}
        </h2>
        <button type="button" class="btn {queue.paused ? 'btn-primary' : 'btn-secondary'}" disabled={busy !== null} onclick={() => act(queue?.paused ? 'resume' : 'pause')}>
          <Icon name={queue.paused ? 'play' : 'pause'} size={18} />{i18n.t(queue.paused ? 'queue.resume' : 'queue.pause')}
        </button>
      </div>
      <p class="muted small">
        {[waitingCount > 0 ? i18n.t('queue.waiting', { count: waitingCount }) : null, i18n.t('queue.calls', { used: queue.callsToday, limit: queue.dailyLimit })].filter(Boolean).join(' · ')}
      </p>
    </section>

    {#if queue.items.length === 0}
      <p class="surface empty muted">{i18n.t('queue.empty')}</p>
    {/if}

    {#if parts.open.length > 0}
      {@const waitingItems = parts.open.filter((item) => isWaiting(item.status))}
      <section class="stack" aria-labelledby="{ids}-open">
        <h2 id="{ids}-open">{i18n.t('queue.open')}</h2>
        <ol class="list">
          {#each parts.open as item (item.requestId)}
            {@render itemRow(item, waitingItems)}
          {/each}
        </ol>
      </section>
    {/if}

    {#if parts.finished.length > 0}
      <section class="stack" aria-labelledby="{ids}-finished">
        <div class="row section-head">
          <h2 id="{ids}-finished">{i18n.t('queue.finished')}</h2>
          {#if parts.finished.some((item) => item.status === 'done' || item.status === 'cancelled')}
            <button type="button" class="btn btn-ghost" disabled={busy !== null} onclick={() => act('clearFinished')}>
              <Icon name="trash" size={18} />{i18n.t('queue.clearFinished')}
            </button>
          {/if}
        </div>
        <ul class="list">
          {#each parts.finished as item (item.requestId)}
            {@render itemRow(item, [])}
          {/each}
        </ul>
      </section>
    {/if}
  {/if}
</Screen>

<style>
  .notify {
    gap: var(--space-3);
    align-items: center;
  }

  .notify p {
    flex: 1;
    margin: 0;
  }

  .summary .state {
    justify-content: space-between;
    flex-wrap: wrap;
    gap: var(--space-3);
  }

  .summary h2 {
    gap: var(--space-2);
    margin: 0;
    font-size: var(--text-lg);
  }

  .section-head {
    justify-content: space-between;
    flex-wrap: wrap;
  }

  .section-head h2 {
    margin: 0;
  }

  .list {
    display: grid;
    gap: var(--space-3);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .item {
    display: grid;
    gap: var(--space-2);
  }

  .head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: var(--space-3);
  }

  .text {
    display: grid;
    gap: 0.125rem;
    min-width: 0;
    color: inherit;
    text-decoration: none;
  }

  a.text:hover .front,
  a.text:focus-visible .front {
    text-decoration: underline;
  }

  .front {
    overflow-wrap: anywhere;
  }

  .head > :global(.chip) {
    flex-shrink: 0;
    white-space: nowrap;
  }

  .meta,
  .small {
    font-size: var(--text-sm);
  }

  .small {
    margin: 0;
  }

  .error {
    gap: var(--space-2);
    margin: 0;
    color: var(--color-danger, var(--color-error));
    font-size: var(--text-sm);
  }

  .actions {
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: var(--space-1);
  }

  .actions:empty {
    display: none;
  }

  .empty {
    margin: 0;
  }

  .progress {
    position: relative;
    height: 4px;
    overflow: hidden;
    border-radius: 2px;
    background: var(--color-primary-soft);
  }

  .progress span {
    position: absolute;
    inset-block: 0;
    width: 40%;
    border-radius: 2px;
    background: var(--color-primary);
    animation: slide 1.4s ease-in-out infinite;
  }

  .spin {
    display: inline-flex;
    animation: pulse 1.6s ease-in-out infinite;
  }

  @keyframes slide {
    from {
      inset-inline-start: -40%;
    }

    to {
      inset-inline-start: 100%;
    }
  }

  @keyframes pulse {
    50% {
      opacity: 0.4;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .progress span,
    .spin {
      animation: none;
    }
  }
</style>
