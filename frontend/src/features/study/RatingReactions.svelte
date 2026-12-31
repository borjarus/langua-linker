<script lang="ts">
  import { onMount } from 'svelte'
  import { RATINGS, type Rating, type RatingPreviewDto } from '../../api/types'
  import { useServices } from '../../app/context'
  import Icon, { type IconName } from '../../components/Icon.svelte'

  interface Props {
    /** Where the card was held, from its top edge; the bar opens above the finger. */
    y: number
    preview: RatingPreviewDto | null
    disabled?: boolean
    onrate: (rating: Rating) => void
    onclose: () => void
  }

  let { y, preview, disabled = false, onrate, onclose }: Props = $props()
  const { i18n } = useServices()
  const ICONS: Record<Rating, IconName> = { Again: 'refresh', Hard: 'faceSad', Good: 'faceSmile', Easy: 'star' }
  /** Gap between the finger and the bar, and the least distance from the top of the screen. */
  const GAP = 16
  const EDGE = 8
  let bar = $state<HTMLElement | null>(null)
  let top = $state(0)

  // Above the finger, but never past the top of the screen (offsets: the opening animation scales the box).
  onMount(() => {
    if (!bar) return
    const cardTop = bar.offsetParent?.getBoundingClientRect().top ?? 0
    top = Math.max(y - bar.offsetHeight - GAP, EDGE - cardTop)
  })
</script>

<svelte:window
  onpointerdowncapture={(event) => {
    if (!bar?.contains(event.target as Node)) onclose()
  }}
  onkeydown={(event) => {
    if (event.key === 'Escape') onclose()
  }}
/>

<div class="reactions" role="group" aria-label={i18n.t('study.rateGroup')} style:top="{top}px" bind:this={bar}>
  {#each RATINGS as rating (rating)}
    {@const name = i18n.t(`study.ratings.${rating}`)}
    {@const interval = preview ? i18n.formatIntervalExact(preview.intervals[rating].intervalSeconds) : null}
    <button
      type="button"
      class="reaction reaction-{rating.toLowerCase()}"
      {disabled}
      aria-label={interval ? i18n.t('study.ratingWithInterval', { rating: name, interval }) : name}
      onclick={() => onrate(rating)}
    >
      <span class="face"><Icon name={ICONS[rating]} size={28} /></span>
      <span class="name">{name}</span>
    </button>
  {/each}
</div>

<style>
  .reactions {
    position: absolute;
    left: 50%;
    z-index: 5;
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: var(--space-1);
    /* Four in a row; two in a row with very large text. */
    width: min(20rem, calc(100% - var(--space-2)));
    padding: var(--space-2);
    border: 1px solid var(--color-border);
    border-radius: 2rem;
    background: var(--color-surface);
    box-shadow: 0 6px 24px rgb(0 0 0 / 28%);
    transform: translateX(-50%);
    animation: pop 140ms ease-out;
    user-select: none;
    -webkit-user-select: none;
  }

  .reaction {
    --tone: var(--color-rating-again);
    display: grid;
    flex: 1 1 3.75rem;
    justify-items: center;
    align-content: start;
    gap: var(--space-1);
    min-width: min-content;
    min-height: var(--touch-target);
    padding: var(--space-1);
    border: 0;
    border-radius: var(--radius-md, 12px);
    background: none;
    color: var(--color-text);
    font: inherit;
    font-size: var(--text-xs);
    line-height: var(--leading-tight);
    cursor: pointer;
  }

  .reaction-hard {
    --tone: var(--color-rating-hard);
  }

  .reaction-good {
    --tone: var(--color-rating-good);
  }

  .reaction-easy {
    --tone: var(--color-rating-easy);
  }

  .face {
    display: grid;
    place-items: center;
    width: 3rem;
    height: 3rem;
    border-radius: 50%;
    background: var(--tone);
    color: var(--color-surface);
    transition: transform 120ms ease-out;
  }

  .reaction:hover:not(:disabled) .face,
  .reaction:active:not(:disabled) .face,
  .reaction:focus-visible .face {
    transform: scale(1.15);
  }

  .reaction:disabled {
    opacity: 0.55;
  }

  @keyframes pop {
    from {
      opacity: 0;
      scale: 0.8;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .reactions {
      animation: none;
    }

    .face {
      transition: none;
    }
  }
</style>
