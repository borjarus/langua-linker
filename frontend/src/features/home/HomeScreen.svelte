<script lang="ts">
  import { toErrorDto } from '../../api/errors'
  import type { DashboardDto, DeckSummaryDto, Id, ResumableSessionDto } from '../../api/types'
  import { useServices } from '../../app/context'
  import { href } from '../../app/routes'
  import Chip from '../../components/Chip.svelte'
  import Dialog from '../../components/Dialog.svelte'
  import DeckCard from '../../components/DeckCard.svelte'
  import EmptyState from '../../components/EmptyState.svelte'
  import Icon from '../../components/Icon.svelte'
  import StatTile from '../../components/StatTile.svelte'
  import { newOperationId } from '../../services/operationId'
  import { useQuery } from '../../services/query.svelte'
  import QueryView from '../shared/QueryView.svelte'
  import Screen from '../shared/Screen.svelte'
  import { StudyController } from '../study/studyController.svelte'
  import { applyDeckOrder, moveDeck, readDeckOrder, saveDeckOrder } from './deckOrder'
  import NewDeckDialog from './NewDeckDialog.svelte'

  const { api, i18n, queries, router, toasts } = useServices()
  const dashboard = useQuery(queries, () => ({
    key: ['dashboard'],
    fetch: () => api.getDashboard(),
    isEmpty: (data) => data.decks.length === 0,
  }))
  const ids = $props.id()
  let starting = $state(false)
  let creating = $state(false)
  let order = $state(readDeckOrder())
  let reordering = $state(false)
  /** Selection mode: several top-level decks picked for one delete. */
  let selecting = $state(false)
  let selected = $state<Id[]>([])
  let confirmingDelete = $state(false)
  let deleting = $state(false)

  /** Explicit handler: starting a session is a mutation and never runs on mount. */
  async function study(deckId: Id | null) {
    if (starting) return
    starting = true
    try {
      const session = await StudyController.start(api, deckId)
      await router.navigate({ name: 'study', params: { deckId: deckId ?? 'all' }, query: { session: session.sessionId } })
    } catch (caught) {
      toasts.show(i18n.tDynamic(toErrorDto(caught).messageKey, 'errors.INTERNAL'), 'error')
    } finally {
      starting = false
    }
  }

  function resume(session: ResumableSessionDto) {
    void router.navigate({ name: 'study', params: { deckId: session.deckId ?? 'all' }, query: { session: session.sessionId } })
  }

  const roots = (decks: DeckSummaryDto[]) => decks.filter((deck) => deck.parentId === null)
  const shown = (decks: DeckSummaryDto[]) => applyDeckOrder(roots(decks), order)

  function move(decks: DeckSummaryDto[], deckId: Id, delta: number) {
    order = moveDeck(shown(decks).map((deck) => deck.id), deckId, delta)
    saveDeckOrder(order)
  }

  function resetOrder() {
    order = []
    saveDeckOrder(order)
  }

  function toggleSelecting() {
    selecting = !selecting
    reordering = false
    selected = []
  }

  function toggleSelected(deckId: Id, checked: boolean) {
    selected = checked ? [...selected, deckId] : selected.filter((id) => id !== deckId)
  }

  /** Every deck under `rootId`, the root included. */
  function treeSize(decks: DeckSummaryDto[], rootId: Id): number {
    const children = decks.filter((deck) => deck.parentId === rootId)
    return 1 + children.reduce((sum, child) => sum + treeSize(decks, child.id), 0)
  }

  function deleteScope(decks: DeckSummaryDto[]) {
    const picked = roots(decks).filter((deck) => selected.includes(deck.id))
    return {
      decks: picked.reduce((sum, deck) => sum + treeSize(decks, deck.id), 0),
      cards: picked.reduce((sum, deck) => sum + deck.counts.total, 0),
    }
  }

  /** One `deleteDeck` per selected top-level deck, in turn; a failure stops the rest. */
  async function deleteSelected(decks: DeckSummaryDto[]) {
    if (deleting) return
    deleting = true
    const picked = roots(decks).filter((deck) => selected.includes(deck.id))
    let deleted = 0
    try {
      for (const deck of picked) {
        await api.deleteDeck({ operationId: newOperationId(), deckId: deck.id, expectedVersion: deck.version })
        deleted += 1
      }
      toasts.show(i18n.t('dashboard.deleteDone', { count: deleted }), 'success')
    } catch (caught) {
      const reason = i18n.tDynamic(toErrorDto(caught).messageKey, 'errors.INTERNAL')
      toasts.show(`${i18n.t('dashboard.deletePartial', { deleted, total: picked.length })} ${reason}`, 'error', 8000)
    } finally {
      deleting = false
      confirmingDelete = false
      selecting = false
      selected = []
      await dashboard.refresh()
    }
  }

  const dueOf = (deck: DeckSummaryDto) => deck.counts.new + deck.counts.learning + deck.counts.review

  /**
   * "No cards" (add or import) is not "nothing due today" (come back later), and neither is
   * "content still being prepared" (wait; the deck cards say so).
   */
  function overall(data: DashboardDto): 'due' | 'noCards' | 'caughtUp' | 'preparing' {
    const top = roots(data.decks)
    const ready = top.filter((deck) => deck.contentState === 'ready')
    if (ready.some((deck) => dueOf(deck) > 0)) return 'due'
    if (ready.length < top.length) return 'preparing'
    return top.every((deck) => deck.counts.total === 0) ? 'noCards' : 'caughtUp'
  }
</script>

<Screen title={i18n.t('dashboard.title')} prototype>
  {#snippet actions()}
    <!-- Local data: refreshing re-reads the collection and never needs the network. -->
    <button type="button" class="btn" disabled={dashboard.fetching} aria-busy={dashboard.fetching} onclick={() => dashboard.refresh()}>
      <Icon name="refresh" />{i18n.t('common.refresh')}
    </button>
    <button type="button" class="btn" onclick={() => (creating = true)}>
      <Icon name="plus" />{i18n.t('deck.newDeck')}
    </button>
  {/snippet}

  <QueryView query={dashboard}>
    {#snippet empty()}
      <EmptyState title={i18n.t('dashboard.emptyTitle')} description={i18n.t('dashboard.emptyBody')}>
        {#snippet actions()}
          <button type="button" class="btn btn-primary" onclick={() => router.navigate({ name: 'settingsTransfer' })}>
            {i18n.t('dashboard.emptyAction')}
          </button>
          <button type="button" class="btn" onclick={() => (creating = true)}>{i18n.t('deck.newDeck')}</button>
        {/snippet}
      </EmptyState>
    {/snippet}
    {#snippet ready(data)}
      {@const state = overall(data)}
      {@const decks = shown(data.decks)}
      {#if data.resumable}
        {@const open = data.resumable}
        <section class="resume surface" aria-labelledby="{ids}-resume">
          <div class="resume-text">
            <h2 id="{ids}-resume">{i18n.t('dashboard.resumeTitle')}</h2>
            <p>{open.deckName ?? i18n.t('dashboard.allDecks')}</p>
            <p class="muted">
              {i18n.t('summary.reviewed', { count: open.reviewedCount })} · {i18n.t('study.remaining', { count: open.remaining })}
            </p>
            {#if open.status === 'paused'}<Chip label={i18n.t('dashboard.paused')} icon="clock" tone="warning" />{/if}
          </div>
          <button type="button" class="btn btn-primary" onclick={() => resume(open)}>{i18n.t('dashboard.resume')}</button>
        </section>
      {/if}

      <section class="stack" aria-labelledby="{ids}-today">
        <h2 id="{ids}-today" class="section-title">{i18n.t('dashboard.today')}</h2>
        {#if data.freeToday}
          <p class="free-today surface"><Icon name="info" />{i18n.t('dashboard.freeToday')}</p>
        {/if}
        <dl class="tiles">
          <StatTile label={i18n.t('dashboard.dueToday')} value={i18n.formatNumber(data.dueToday)} tone="info" />
          <StatTile
            label={i18n.t('dashboard.studiedToday')}
            value={i18n.formatNumber(data.studiedToday)}
            hint={`${i18n.t('dashboard.goal')}: ${i18n.formatNumber(data.dailyGoal)}`}
            tone="success"
          >
            <meter min="0" max={Math.max(data.dailyGoal, 1)} value={Math.min(data.studiedToday, data.dailyGoal)} aria-label={i18n.t('dashboard.goalProgress')}></meter>
          </StatTile>
          <StatTile label={i18n.t('dashboard.streak', { count: data.streakDays })} value={i18n.formatNumber(data.streakDays)} hint={i18n.t('dashboard.streakHint')} tone="warning" />
        </dl>

        {#if state === 'due'}
          <button type="button" class="btn btn-primary study-all" disabled={starting} aria-busy={starting} onclick={() => study(null)}>
            {i18n.t('dashboard.studyAll')}
          </button>
        {:else if state === 'noCards'}
          <EmptyState title={i18n.t('dashboard.noCardsTitle')} description={i18n.t('dashboard.noCardsBody')}>
            {#snippet actions()}
              <a class="btn btn-primary" href={href({ name: 'editor' })}>{i18n.t('deck.addCards')}</a>
              <a class="btn" href={href({ name: 'settingsTransfer' })}>{i18n.t('dashboard.importCards')}</a>
            {/snippet}
          </EmptyState>
        {:else if state === 'caughtUp'}
          <EmptyState
            title={i18n.t('dashboard.caughtUpTitle')}
            description={data.nextDueAt
              ? `${i18n.t('dashboard.caughtUpBody')} ${i18n.t('dashboard.nextReview', { date: i18n.formatDate(data.nextDueAt, { dateStyle: 'full' }) })}`
              : i18n.t('dashboard.caughtUpBody')}
            icon="check"
          >
            {#snippet actions()}
              <a class="btn" href={href({ name: 'browser' })}>{i18n.t('nav.browser')}</a>
              <a class="btn" href={href({ name: 'stats' })}>{i18n.t('nav.stats')}</a>
              <a class="btn" href={href({ name: 'editor' })}>{i18n.t('deck.addCards')}</a>
            {/snippet}
          </EmptyState>
        {/if}
      </section>

      <section class="stack" aria-labelledby="{ids}-decks">
        <div class="row decks-header">
          <h2 id="{ids}-decks" class="section-title">{i18n.t('dashboard.decks')}</h2>
          <div class="row">
            {#if decks.length > 1 && !selecting}
              <button type="button" class="btn" class:btn-primary={reordering} aria-pressed={reordering} onclick={() => (reordering = !reordering)}>
                <Icon name={reordering ? 'check' : 'sort'} />{i18n.t(reordering ? 'dashboard.reorderDone' : 'dashboard.reorder')}
              </button>
            {/if}
            {#if decks.length > 0 && !reordering}
              <button type="button" class="btn" aria-pressed={selecting} onclick={toggleSelecting}>
                <Icon name={selecting ? 'close' : 'check'} />{i18n.t(selecting ? 'dashboard.selectDone' : 'dashboard.select')}
              </button>
            {/if}
          </div>
        </div>
        {#if selecting}
          {@const scope = deleteScope(data.decks)}
          <p class="muted">{i18n.t('dashboard.selectHint')}</p>
          <div class="row select-actions">
            {#if selected.length < decks.length}
              <button type="button" class="btn btn-ghost" onclick={() => (selected = decks.map((deck) => deck.id))}>{i18n.t('dashboard.selectAll')}</button>
            {:else}
              <button type="button" class="btn btn-ghost" onclick={() => (selected = [])}>{i18n.t('dashboard.selectNone')}</button>
            {/if}
            <button type="button" class="btn btn-danger" disabled={selected.length === 0} onclick={() => (confirmingDelete = true)}>
              <Icon name="trash" />{i18n.t('dashboard.deleteSelected', { count: selected.length })}
            </button>
          </div>
          <ul class="order">
            {#each decks as deck (deck.id)}
              <li>
                <label class="order-item select-item surface" class:picked={selected.includes(deck.id)}>
                  <input
                    type="checkbox"
                    checked={selected.includes(deck.id)}
                    aria-label={i18n.t('dashboard.selectDeck', { name: deck.name })}
                    onchange={(event) => toggleSelected(deck.id, event.currentTarget.checked)}
                  />
                  <span class="order-name" dir="auto">{deck.name}</span>
                  <span class="muted">{i18n.t('deck.cards', { count: deck.counts.total })}</span>
                </label>
              </li>
            {/each}
          </ul>
          <!-- Destructive: names the whole scope; a stray backdrop tap must not decide it. -->
          <Dialog open={confirmingDelete} title={i18n.t('dashboard.deleteTitle', { count: selected.length })} onclose={() => !deleting && (confirmingDelete = false)} dismissible={false}>
            <div class="stack">
              <p>{i18n.t('dashboard.deleteScope', { decks: scope.decks, cards: scope.cards })}</p>
              <p class="muted">{i18n.t('deck.delete.irreversible')}</p>
            </div>
            {#snippet actions()}
              <button type="button" class="btn" disabled={deleting} onclick={() => (confirmingDelete = false)}>{i18n.t('common.cancel')}</button>
              <button type="button" class="btn btn-danger" disabled={deleting} aria-busy={deleting} onclick={() => deleteSelected(data.decks)}>
                {i18n.t('dashboard.deleteConfirm')}
              </button>
            {/snippet}
          </Dialog>
        {:else if reordering}
          <p class="muted">{i18n.t('dashboard.reorderHint')}</p>
          <ol class="order" aria-labelledby="{ids}-decks">
            {#each decks as deck, index (deck.id)}
              <li class="order-item surface">
                <span class="order-name" dir="auto">{deck.name}</span>
                <button
                  type="button"
                  class="btn btn-ghost btn-icon"
                  disabled={index === 0}
                  aria-label={i18n.t('dashboard.moveUp', { name: deck.name })}
                  onclick={() => move(data.decks, deck.id, -1)}
                >
                  <Icon name="chevronUp" />
                </button>
                <button
                  type="button"
                  class="btn btn-ghost btn-icon"
                  disabled={index === decks.length - 1}
                  aria-label={i18n.t('dashboard.moveDown', { name: deck.name })}
                  onclick={() => move(data.decks, deck.id, 1)}
                >
                  <Icon name="chevronDown" />
                </button>
              </li>
            {/each}
          </ol>
          {#if order.length > 0}
            <button type="button" class="btn btn-ghost reset-order" onclick={resetOrder}>{i18n.t('dashboard.reorderReset')}</button>
          {/if}
        {:else}
          <ul class="decks">
            {#each decks as deck (deck.id)}
              <li><DeckCard {deck} onstudy={(selected) => study(selected.id)} /></li>
            {/each}
          </ul>
        {/if}
      </section>
    {/snippet}
  </QueryView>
</Screen>

<NewDeckDialog
  open={creating}
  decks={dashboard.state.status === 'ready' ? dashboard.state.data.decks : []}
  onclose={() => (creating = false)}
  oncreated={(created) => {
    creating = false
    toasts.show(i18n.t('deck.created', { name: created.deck.name }), 'success')
  }}
/>

<style>
  .free-today {
    display: flex;
    align-items: start;
    gap: var(--space-2);
    margin: 0;
  }

  .resume {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    border-color: var(--color-primary);
  }

  .resume-text {
    display: grid;
    gap: var(--space-1);
    min-width: 0;
  }

  .resume h2,
  .section-title {
    font-size: var(--text-lg);
  }

  .tiles {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 10rem), 1fr));
    gap: var(--space-3);
    margin: 0;
  }

  .tiles meter {
    width: 100%;
  }

  .study-all {
    width: 100%;
  }

  .decks-header {
    justify-content: space-between;
  }

  .order {
    display: grid;
    gap: var(--space-2);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .order-item {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    padding-block: var(--space-1);
  }

  .order-name {
    flex: 1 1 auto;
    min-width: 0;
    font-weight: var(--weight-medium);
    overflow-wrap: anywhere;
  }

  .select-actions {
    justify-content: space-between;
  }

  .select-item {
    cursor: pointer;
    padding-block: var(--space-2);
  }

  .select-item input {
    inline-size: 1.25rem;
    block-size: 1.25rem;
    flex: none;
  }

  .select-item.picked {
    border-color: var(--color-error);
  }

  .reset-order {
    justify-self: start;
  }

  .decks {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(100%, 20rem), 1fr));
    gap: var(--space-4);
    margin: 0;
    padding: 0;
    list-style: none;
  }
</style>
