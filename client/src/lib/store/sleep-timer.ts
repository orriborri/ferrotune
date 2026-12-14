import { atom } from "jotai";

/**
 * Per tab, not synced: each device has its own sleep timer. `minutes` pauses at
 * `endsAt` (epoch ms); `endOfTrack` pauses when the track playing at that moment ends.
 */
export type SleepTimer =
  { kind: "minutes"; endsAt: number } | { kind: "endOfTrack" };

export const sleepTimerAtom = atom<SleepTimer | null>(null);

/** Volume fades over this many seconds before the timer pauses playback. */
export const SLEEP_FADE_SECONDS = 30;
