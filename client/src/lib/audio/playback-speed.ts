/** The rates a podcast Episode can play at, in the order the menu lists them. */
export const PLAYBACK_SPEEDS = [0.75, 1, 1.25, 1.5, 1.75, 2, 2.5, 3] as const;

export function formatPlaybackSpeed(speed: number): string {
  return `${speed}×`;
}
