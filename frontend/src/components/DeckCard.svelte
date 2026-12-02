<script lang="ts">
  import type { DeckSummaryDto } from '../api/types'
  import { useServices } from '../app/context'
  import { href } from '../app/routes'
  import { levelLabel } from '../features/deck/level'
  import Chip from './Chip.svelte'
  import Icon from './Icon.svelte'

  interface Props {
    deck: DeckSummaryDto
    onstudy: (deck: DeckSummaryDto) => void
  }

  let { deck, onstudy }: Props = $props()
  const { i18n } = useServices()
  const headingId = $props.id()
  const due = $derived(deck.counts.new + deck.counts.learning + deck.counts.review)
  const preparing = $derived(deck.contentState === 'preparing')
  /** Every deck folds to its header; decks in study start open, reference-only decks folded. */
  let toggled = $state<boolean | null>(null)
  const expanded = $derived(toggled ?? deck.inStudy)
</script>

<article class="deck surface" aria-labelledby={headingId}>
  <header class="header">
    <div class="title">
      <h3 id={headingId}>
        <a href={href({ name: 'deck', params: { id: deck.id } })} aria-label={i18n.t('deck.open', { name: deck.name })}>{deck.name}</a>
      </h3>
      <button
        type="button"
        class="btn btn-ghost btn-icon toggle"
        aria-expanded={expanded}
        aria-controls="{headingId}-body"
        aria-label={i18n.t(expanded ? 'deck.hideDetails' : 'deck.showDetails', { name: deck.name })}
        onclick={() => (toggled = !expanded)}
      >
        <Icon name={expanded ? 'chevronUp' : 'chevronDown'} />
      </button>
    </div>
    <div class="row">
      <Chip label={i18n.t(`deck.targetLanguages.${deck.targetLanguage}`)} tone="primary" />
      <Chip label={i18n.t(`deck.types.${deck.deckType}`)} />
      {#if deck.level}<Chip label={i18n.t('deck.level', { level: levelLabel(deck.level) })} tone="info" />{/if}
      {#if deck.bundled}<Chip label={i18n.t('deck.bundled')} icon="check" />{/if}
      {#if !deck.inStudy}<Chip label={i18n.t('deck.notInStudy')} icon="book" tone="warning" />{/if}
    </div>
  </header>

  {#if expanded}
    <div id="{headingId}-body" class="body">
      {#if preparing}
        <p class="muted row"><Icon name="clock" />{i18n.t('deck.preparing')}</p>
      {:else}
        <dl class="counts">
          <div class="count new"><dt>{i18n.t('deck.counts.new')}</dt><dd>{i18n.formatNumber(deck.counts.new)}</dd></div>
          <div class="count learning"><dt>{i18n.t('deck.counts.learning')}</dt><dd>{i18n.formatNumber(deck.counts.learning)}</dd></div>
          <div class="count review"><dt>{i18n.t('deck.counts.review')}</dt><dd>{i18n.formatNumber(deck.counts.review)}</dd></div>
          {#if deck.counts.overdue > 0}
            <div class="count overdue"><dt>{i18n.t('deck.counts.overdue')}</dt><dd>{i18n.formatNumber(deck.counts.overdue)}</dd></div>
          {/if}
        </dl>
        <div class="progress">
          <span class="muted">{i18n.t('deck.progress')}: {i18n.formatPercent(deck.progress)}</span>
          <meter min="0" max="1" value={deck.progress} aria-label={i18n.t('deck.progress')}></meter>
        </div>
      {/if}

      <footer class="row footer">
        <span class="muted">{i18n.t('deck.cards', { count: deck.counts.total })}</span>
        {#if due > 0 && !preparing}
          <button type="button" class="btn btn-primary" aria-label={i18n.t('deck.studyDeck', { name: deck.name })} onclick={() => onstudy(deck)}>
            {i18n.t('deck.study')}
          </button>
        {:else if !preparing && deck.counts.total === 0}
          <!-- "No cards" is not "nothing due": offer the action that fixes it. -->
          <a class="btn" href={href({ name: 'editor', query: { deckId: deck.id } })} aria-label={i18n.t('deck.addCardsTo', { name: deck.name })}>
            {i18n.t('deck.addCards')}
          </a>
        {:else if !preparing}
          <span class="muted">{i18n.t('deck.noDue')}</span>
        {/if}
      </footer>
    </div>
  {/if}
</article>

<style>
  .deck {
    display: grid;
    gap: var(--space-3);
  }

  .header,
  .body {
    display: grid;
    gap: var(--space-2);
  }

  .body {
    gap: var(--space-3);
  }

  .title {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
  }

  /* The touch target overhangs the heading instead of pushing the chips down. */
  .toggle {
    flex: none;
    margin-block: calc(-1 * var(--space-2));
  }

  .title h3 {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  h3 a {
    color: inherit;
    text-decoration: none;
  }

  h3 a:hover {
    text-decoration: underline;
  }

  .counts {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2) var(--space-4);
    margin: 0;
  }

  .count {
    display: grid;
    padding-inline-start: var(--space-2);
    border-inline-start: 4px solid var(--color-border);
  }

  .count dt {
    color: var(--color-text-muted);
    font-size: var(--text-xs);
  }

  .count dd {
    margin: 0;
    font-weight: var(--weight-bold);
    font-variant-numeric: tabular-nums;
  }

  .new {
    border-color: var(--color-state-new);
  }

  .learning {
    border-color: var(--color-state-learning);
  }

  .review {
    border-color: var(--color-state-review);
  }

  .overdue {
    border-color: var(--color-state-relearning);
  }

  .progress {
    display: grid;
    gap: var(--space-1);
    font-size: var(--text-sm);
  }

  meter {
    width: 100%;
  }

  .footer {
    justify-content: space-between;
  }
</style>
