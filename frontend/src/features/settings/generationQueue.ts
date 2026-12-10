import type { GenerationQueueItemDto, GenerationQueueStatus } from '../../api/types'

/** Requests still in the queue: running, waiting or waiting for the network. */
export function isOpen(status: GenerationQueueStatus): boolean {
  return status === 'running' || status === 'waiting' || status === 'offlineQueued'
}

/** Requests that wait for their turn and can be moved. */
export function isWaiting(status: GenerationQueueStatus): boolean {
  return status === 'waiting' || status === 'offlineQueued'
}

/** The queue as the backend orders it, split into open requests and the rest (failed, finished). */
export function splitQueue(items: readonly GenerationQueueItemDto[]): { open: GenerationQueueItemDto[]; finished: GenerationQueueItemDto[] } {
  return {
    open: items.filter((item) => isOpen(item.status)),
    finished: items.filter((item) => !isOpen(item.status)),
  }
}

/** The background indicator shows while a request runs or waits and the queue is not paused. */
export function queueBusy(queue: { paused: boolean; running: boolean; items: readonly GenerationQueueItemDto[] } | null): boolean {
  if (!queue || queue.paused) return false
  return queue.running || queue.items.some((item) => item.status === 'running' || item.status === 'waiting')
}
