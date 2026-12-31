import type { Action } from 'svelte/action'

/** Shorter than Android's own long press (≥ 400 ms), so a selection never starts under the bar. */
export const HOLD_MS = 380
/** Movement that turns a press into a scroll or a drag. */
const MOVE_PX = 10
/** Space around the glyphs that still counts as text: a finger is not exact. */
const TEXT_MARGIN_PX = 6

/** Whether the point is on (or right next to) visible text of `root`. */
export function isOverText(root: Node, x: number, y: number): boolean {
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT)
  const range = document.createRange()
  while (walker.nextNode()) {
    if (!walker.currentNode.textContent?.trim()) continue
    range.selectNodeContents(walker.currentNode)
    // Optional call: jsdom has no layout.
    for (const box of range.getClientRects?.() ?? []) {
      if (x >= box.left - TEXT_MARGIN_PX && x <= box.right + TEXT_MARGIN_PX && y >= box.top - TEXT_MARGIN_PX && y <= box.bottom + TEXT_MARGIN_PX) return true
    }
  }
  return false
}

/**
 * Press and hold on a free spot of the element: not on text (holding text selects it, as
 * everywhere) and not on a control. Reports the point relative to the element.
 */
export const freeHold: Action<HTMLElement, (point: { x: number; y: number }) => void> = (node, onhold) => {
  let callback = onhold
  let timer: ReturnType<typeof setTimeout> | undefined
  let start: { x: number; y: number } | null = null

  const end = () => {
    clearTimeout(timer)
    start = null
    node.style.removeProperty('user-select')
    node.style.removeProperty('-webkit-user-select')
  }

  const down = (event: PointerEvent) => {
    end()
    if (event.isPrimary === false || event.button !== 0) return
    if ((event.target as Element).closest('button, a, input, [role="button"]')) return
    const { clientX: x, clientY: y } = event
    if (isOverText(node, x, y)) return
    start = { x, y }
    // Otherwise the WebView selects the nearest word when the finger rests beside the text.
    node.style.setProperty('user-select', 'none')
    node.style.setProperty('-webkit-user-select', 'none')
    timer = setTimeout(() => {
      const box = node.getBoundingClientRect()
      callback({ x: x - box.left, y: y - box.top })
    }, HOLD_MS)
  }

  const move = (event: PointerEvent) => {
    if (start && Math.hypot(event.clientX - start.x, event.clientY - start.y) > MOVE_PX) end()
  }

  const menu = (event: Event) => {
    if (start) event.preventDefault()
  }

  node.addEventListener('pointerdown', down)
  node.addEventListener('contextmenu', menu)
  window.addEventListener('pointermove', move)
  window.addEventListener('pointerup', end)
  window.addEventListener('pointercancel', end)
  return {
    update: (next) => (callback = next),
    destroy: () => {
      end()
      node.removeEventListener('pointerdown', down)
      node.removeEventListener('contextmenu', menu)
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', end)
      window.removeEventListener('pointercancel', end)
    },
  }
}
