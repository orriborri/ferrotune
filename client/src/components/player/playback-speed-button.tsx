import { useState } from "react";
import { useAtomValue } from "jotai";
import { useQueryClient, type QueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { getClient } from "@/lib/api/client";
import type { PodcastEpisodeView } from "@/lib/api/generated/PodcastEpisodeView";
import { useSongEpisode } from "@/lib/hooks/use-podcast-progress";
import {
  formatPlaybackSpeed,
  PLAYBACK_SPEEDS,
} from "@/lib/audio/playback-speed";
import { currentSongAtom } from "@/lib/store/server-queue";
import { cn } from "@/lib/utils";

/** Sets a show's speed on every cached Episode view of it, so the player and the lists agree at once. */
function setShowSpeed(
  queryClient: QueryClient,
  subscriptionId: number,
  speed: number,
) {
  queryClient.setQueriesData<PodcastEpisodeView | null>(
    { queryKey: ["podcasts", "song-episode"] },
    (view) =>
      view && view.subscriptionId === subscriptionId
        ? { ...view, playbackSpeed: speed }
        : view,
  );
}

/** Speed menu for the show of the Episode playing. Hidden for music. */
export function PlaybackSpeedButton({ className }: { className?: string }) {
  const songId = useAtomValue(currentSongAtom)?.id ?? null;
  const { data: episode } = useSongEpisode(songId, true);
  const queryClient = useQueryClient();
  const [open, setOpen] = useState(false);

  if (!episode) return null;

  const choose = (speed: number) => {
    setOpen(false);
    const { subscriptionId, playbackSpeed: previous } = episode;
    if (speed === previous) return;
    const client = getClient();
    if (!client) return;
    setShowSpeed(queryClient, subscriptionId, speed);
    client
      .updatePodcastSubscription(subscriptionId, { playbackSpeed: speed })
      .catch((error: unknown) => {
        // Revert only if nothing newer has set the show's speed meanwhile.
        const stillThis = queryClient
          .getQueriesData<PodcastEpisodeView | null>({
            queryKey: ["podcasts", "song-episode"],
          })
          .some(
            ([, view]) =>
              view?.subscriptionId === subscriptionId &&
              view.playbackSpeed === speed,
          );
        if (stillThis) setShowSpeed(queryClient, subscriptionId, previous);
        toast.error(
          error instanceof Error ? error.message : "Playback speed not saved",
        );
      });
  };

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          variant="ghost"
          size="sm"
          className={cn("h-8 px-2 text-xs tabular-nums", className)}
          aria-label={`Playback speed, ${formatPlaybackSpeed(episode.playbackSpeed)}`}
          title="Playback speed for this show"
        >
          {formatPlaybackSpeed(episode.playbackSpeed)}
        </Button>
      </PopoverTrigger>
      <PopoverContent side="top" align="end" className="w-auto p-1">
        <div className="flex flex-col">
          {PLAYBACK_SPEEDS.map((speed) => (
            <Button
              key={speed}
              variant="ghost"
              size="sm"
              className={cn(
                "justify-start tabular-nums",
                speed === episode.playbackSpeed && "text-primary",
              )}
              aria-pressed={speed === episode.playbackSpeed}
              onClick={() => choose(speed)}
            >
              {formatPlaybackSpeed(speed)}
            </Button>
          ))}
        </div>
      </PopoverContent>
    </Popover>
  );
}
