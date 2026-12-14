import { useEffect, useRef } from "react";
import { useAtomValue, useStore } from "jotai";
import {
  useQuery,
  useQueryClient,
  type QueryClient,
} from "@tanstack/react-query";
import { FerrotuneApiError, getClient } from "@/lib/api/client";
import type { PodcastEpisodeView } from "@/lib/api/generated/PodcastEpisodeView";
import {
  currentTimeAtom,
  durationAtom,
  playbackStateAtom,
} from "@/lib/store/player";
import { currentSongAtom } from "@/lib/store/server-queue";
import { isAudioOwnerAtom, isRemoteControllingAtom } from "@/lib/store/session";
import { useAudioEngine } from "@/lib/audio/hooks";
import { audioElements } from "@/lib/audio/web-audio";

/** Saves the position this often while playing, so a closed tab loses at most this much. */
const PROGRESS_INTERVAL_MS = 15_000;
/** The server marks an Episode Played within this many seconds of its end; mid-playback saves must not. */
const PLAYED_WINDOW_SECONDS = 30;

interface PendingProgress {
  episodeId: number;
  songId: string;
  seconds: number;
}

export const songEpisodeQueryKey = (songId: string) =>
  ["podcasts", "song-episode", songId] as const;

/** The Episode behind a Song, or null for a music Song. Shared by the progress hook and the player controls. */
export function useSongEpisode(songId: string | null, enabled: boolean) {
  return useQuery({
    queryKey: songEpisodeQueryKey(songId ?? ""),
    queryFn: async (): Promise<PodcastEpisodeView | null> => {
      const client = getClient();
      if (!client || songId === null) throw new Error("Not connected");
      try {
        return await client.getPodcastSongEpisode(songId);
      } catch (error) {
        if (error instanceof FerrotuneApiError && error.status === 404) {
          return null;
        }
        throw error;
      }
    },
    enabled: songId !== null && enabled,
    retry: false,
    // A music Song stays "not an Episode"; an Episode is refetched for its fresh position.
    staleTime: (query) => (query.state.data === null ? Infinity : 0),
  });
}

/** Best effort: a failed save is retried by the next one, and the player never waits on it. */
function saveProgress(queryClient: QueryClient, pending: PendingProgress) {
  const client = getClient();
  // Under 1 s is a sleep-timer pause at the start of the next track, not listening.
  if (!client || pending.seconds < 1) return;
  client
    .savePodcastProgress(pending.episodeId, Math.round(pending.seconds * 1000))
    .then((view) =>
      queryClient.setQueryData(songEpisodeQueryKey(pending.songId), view),
    )
    .catch((error: unknown) =>
      console.debug("Podcast progress not saved", error),
    );
}

/**
 * Resumes a podcast Song at its saved position and saves its progress while it
 * plays. Music Songs answer 404, which is cached as "not an Episode" per Song.
 * Only the tab that owns audio (and is not remote-controlling another) reads,
 * seeks or saves. Mounted once next to the audio engine.
 */
export function usePodcastProgress() {
  const store = useStore();
  const queryClient = useQueryClient();
  const currentSong = useAtomValue(currentSongAtom);
  const playbackState = useAtomValue(playbackStateAtom);
  const isAudioOwner = useAtomValue(isAudioOwnerAtom);
  const isRemoteControlling = useAtomValue(isRemoteControllingAtom);
  const { seek } = useAudioEngine();
  const songId = currentSong?.id ?? null;
  const audible = isAudioOwner && !isRemoteControlling;

  const { data: episode, fetchStatus } = useSongEpisode(songId, audible);
  const episodeId = episode?.id ?? null;
  const episodeDuration = episode?.durationSeconds ?? null;

  const activeRef = useRef<{ episodeId: number; songId: string } | null>(null);
  const playingRef = useRef(false);
  const pendingRef = useRef<PendingProgress | null>(null);
  const resumedSongRef = useRef<string | null>(null);

  useEffect(() => {
    activeRef.current =
      episodeId !== null && songId !== null && audible
        ? { episodeId, songId }
        : null;
    playingRef.current = audible && playbackState === "playing";
  }, [episodeId, songId, playbackState, audible]);

  // Losing audio ownership (another device or tab took over) saves what this
  // tab had, then forgets it, so a later event can't send a stale position.
  // Gaining it with a Song current means this tab takes playback over where the
  // other left off, so the server's older position is not seeked to.
  const prevAudibleRef = useRef(audible);
  useEffect(() => {
    const wasAudible = prevAudibleRef.current;
    prevAudibleRef.current = audible;
    if (wasAudible && !audible) {
      const pending = pendingRef.current;
      pendingRef.current = null;
      if (pending) saveProgress(queryClient, pending);
    }
    if (!wasAudible && audible && songId !== null) {
      resumedSongRef.current = songId;
    }
  }, [audible, songId, queryClient]);

  // Keeps the latest position of the playing Episode in memory, so a save
  // never needs the time at the moment it is sent (the Song may have changed).
  useEffect(
    () =>
      store.sub(currentTimeAtom, () => {
        const active = activeRef.current;
        if (!active || !playingRef.current) return;
        if (store.get(currentSongAtom)?.id !== active.songId) return;
        const seconds = store.get(currentTimeAtom);
        if (seconds > 0) pendingRef.current = { ...active, seconds };
      }),
    [store],
  );

  // Saves what was pending for the previous Song when the Song changes or the
  // player unmounts, and lets the next play of this Song resume again.
  useEffect(
    () => () => {
      const pending = pendingRef.current;
      pendingRef.current = null;
      resumedSongRef.current = null;
      if (pending) saveProgress(queryClient, pending);
    },
    [songId, queryClient],
  );

  // Saves on pause and when the Song ends.
  useEffect(() => {
    if (playbackState !== "paused" && playbackState !== "ended") return;
    const pending = pendingRef.current;
    pendingRef.current = null;
    if (pending) saveProgress(queryClient, pending);
  }, [playbackState, queryClient]);

  // Saves every interval while playing, except near the end: that would mark
  // the Episode Played mid-playback. The end and pause still save.
  useEffect(() => {
    if (episodeId === null || playbackState !== "playing" || !audible) return;
    const timer = setInterval(() => {
      const pending = pendingRef.current;
      if (!pending) return;
      // The server judges Played by the feed's duration when it gives one.
      const playerDuration = store.get(durationAtom);
      const limit = Math.min(
        playerDuration > 0 ? playerDuration : Infinity,
        episodeDuration ?? Infinity,
      );
      if (
        Number.isFinite(limit) &&
        pending.seconds >= limit - PLAYED_WINDOW_SECONDS
      ) {
        return;
      }
      pendingRef.current = null;
      saveProgress(queryClient, pending);
    }, PROGRESS_INTERVAL_MS);
    return () => clearInterval(timer);
  }, [episodeId, episodeDuration, playbackState, audible, queryClient, store]);

  // Page unload: the request is keepalive so it can finish after the page is gone.
  useEffect(() => {
    const onPageHide = () => {
      const active = activeRef.current;
      if (active && playingRef.current) {
        const seconds = store.get(currentTimeAtom);
        if (seconds > 0) pendingRef.current = { ...active, seconds };
      }
      const pending = pendingRef.current;
      pendingRef.current = null;
      if (pending && pending.seconds > 0) {
        getClient()?.savePodcastProgressOnExit(
          pending.episodeId,
          Math.round(pending.seconds * 1000),
        );
      }
    };
    window.addEventListener("pagehide", onPageHide);
    return () => window.removeEventListener("pagehide", onPageHide);
  }, [store]);

  // Resumes once per Song, when it starts playing with a saved position. Waits
  // for a fresh answer, so a cached position from before another device or tab
  // isn't used.
  useEffect(() => {
    if (!episode || songId === null || !audible) return;
    if (playbackState !== "playing" || fetchStatus !== "idle") return;
    if (resumedSongRef.current === songId) return;
    resumedSongRef.current = songId;
    if (episode.started && episode.positionMs > 0) {
      seek(episode.positionMs / 1000);
    }
  }, [episode, songId, playbackState, fetchStatus, audible, seek]);
}

/**
 * Plays the current podcast Episode at its show's speed, and music at 1x. Set
 * on both audio elements, since the next track may load into either. Mounted
 * per account (see AccountPlayerHooks), so its query uses the current client.
 */
export function usePodcastPlaybackRate() {
  const songId = useAtomValue(currentSongAtom)?.id ?? null;
  const isAudioOwner = useAtomValue(isAudioOwnerAtom);
  const isRemoteControlling = useAtomValue(isRemoteControllingAtom);
  const audible = isAudioOwner && !isRemoteControlling;
  const { data: episode } = useSongEpisode(songId, audible);
  const rate = audible && episode ? episode.playbackSpeed : 1;
  useEffect(() => {
    for (const el of audioElements) {
      if (!el) continue;
      el.defaultPlaybackRate = rate;
      el.playbackRate = rate;
      el.preservesPitch = true;
    }
  }, [rate, songId]);
}
