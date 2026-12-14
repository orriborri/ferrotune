import { useEffect, useRef } from "react";
import { useAtomValue, useStore } from "jotai";
import { sleepTimerAtom, SLEEP_FADE_SECONDS } from "@/lib/store/sleep-timer";
import {
  effectiveVolumeAtom,
  durationAtom,
  currentTimeAtom,
  playbackStateAtom,
} from "@/lib/store/player";
import { currentSongAtom } from "@/lib/store/server-queue";
import { isAudioOwnerAtom, isRemoteControllingAtom } from "@/lib/store/session";
import { audioElements } from "@/lib/audio/web-audio";
import { useAudioEngine } from "@/lib/audio/hooks";

/** How often the timer checks the clock and the track. */
const TICK_MS = 100;
/** An end-of-track timer pauses this close to the end, before the engine moves on. */
const END_OF_TRACK_PAUSE_SECONDS = 0.5;

/**
 * Sets the volume of both elements. iOS Safari makes `audio.volume` read-only,
 * so the fade does nothing there; the pause still happens.
 */
function setVolume(volume: number) {
  for (const el of audioElements) {
    if (el) el.volume = volume;
  }
}

/**
 * Runs this tab's sleep timer. A minute timer fades over its last
 * SLEEP_FADE_SECONDS and pauses at its end. An end-of-track timer fades over the
 * end of the track and pauses just before it; if the track changes first (it
 * ended and the queue moved on, or the user skipped) it pauses at once and the
 * timer ends. Pausing keeps the queue. The volume is restored afterwards.
 * While this tab controls another device it pauses that device without a fade,
 * and an end-of-track timer waits, since the remote's track length is unknown.
 * Mounted once next to the audio engine.
 */
export function useSleepTimer() {
  const store = useStore();
  const timer = useAtomValue(sleepTimerAtom);
  const { pause } = useAudioEngine();
  const pauseRef = useRef(pause);
  useEffect(() => {
    pauseRef.current = pause;
  });

  useEffect(() => {
    if (!timer) return;

    const endTimer = () => {
      store.set(sleepTimerAtom, null);
      pauseRef.current();
    };

    // An end-of-track timer also ends when the track changes (the first song
    // seen after arming only sets the baseline) or the queue ends.
    let trackSongId = store.get(currentSongAtom)?.id ?? null;
    const unsubscribes =
      timer.kind === "endOfTrack"
        ? [
            store.sub(currentSongAtom, () => {
              const songId = store.get(currentSongAtom)?.id ?? null;
              if (songId === trackSongId) return;
              const previous = trackSongId;
              trackSongId = songId;
              if (previous !== null && store.get(sleepTimerAtom) === timer) {
                endTimer();
              }
            }),
            store.sub(playbackStateAtom, () => {
              const state = store.get(playbackStateAtom);
              if (
                (state === "ended" || state === "idle") &&
                store.get(sleepTimerAtom) === timer
              ) {
                endTimer();
              }
            }),
          ]
        : [];

    const tick = () => {
      const audible =
        store.get(isAudioOwnerAtom) && !store.get(isRemoteControllingAtom);
      let remainingSeconds: number;
      let fadeSeconds = SLEEP_FADE_SECONDS;
      if (timer.kind === "minutes") {
        remainingSeconds = (timer.endsAt - Date.now()) / 1000;
      } else {
        const duration = store.get(durationAtom);
        // Unknown or endless length: only the track-change path can end it.
        if (!audible || !Number.isFinite(duration) || duration <= 0) return;
        remainingSeconds = duration - store.get(currentTimeAtom);
        fadeSeconds = Math.min(SLEEP_FADE_SECONDS, duration);
      }

      const pauseAt = timer.kind === "minutes" ? 0 : END_OF_TRACK_PAUSE_SECONDS;
      if (remainingSeconds <= pauseAt) {
        // The effect's cleanup restores the volume once the timer is cleared.
        endTimer();
      } else if (audible && remainingSeconds < fadeSeconds) {
        setVolume(
          store.get(effectiveVolumeAtom) * (remainingSeconds / fadeSeconds),
        );
      }
    };

    const interval = setInterval(tick, TICK_MS);
    return () => {
      clearInterval(interval);
      for (const unsubscribe of unsubscribes) unsubscribe();
      setVolume(store.get(effectiveVolumeAtom));
    };
  }, [store, timer]);
}
