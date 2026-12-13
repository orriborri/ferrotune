import { useState } from "react";
import { useSetAtom } from "jotai";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import {
  ChevronDown,
  ChevronUp,
  Download,
  Loader2,
  Play,
  RotateCcw,
  Trash2,
} from "lucide-react";
import { getClient } from "@/lib/api/client";
import type { PodcastEpisodeView } from "@/lib/api/generated/PodcastEpisodeView";
import { startQueueAtom } from "@/lib/store/server-queue";
import { formatDuration } from "@/lib/utils/format";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { formatPodcastDate, htmlToText } from "@/components/podcasts/format";

interface EpisodeRowProps {
  episode: PodcastEpisodeView;
}

export function EpisodeRow({ episode }: EpisodeRowProps) {
  const queryClient = useQueryClient();
  const startQueue = useSetAtom(startQueueAtom);
  const [notesOpen, setNotesOpen] = useState(false);

  const refresh = () =>
    queryClient.invalidateQueries({ queryKey: ["podcasts"] });
  const client = () => {
    const api = getClient();
    if (!api) throw new Error("Not connected");
    return api;
  };

  const fetchMutation = useMutation({
    mutationFn: () => client().fetchPodcastEpisode(episode.id),
    onSuccess: refresh,
  });
  const discardMutation = useMutation({
    mutationFn: () => client().discardPodcastEpisode(episode.id),
    onSuccess: refresh,
  });
  const playedMutation = useMutation({
    mutationFn: () =>
      client().setPodcastEpisodePlayed(episode.id, !episode.played),
    onSuccess: refresh,
  });

  const date = formatPodcastDate(episode.publishedAt);
  const notes = episode.showNotes ? htmlToText(episode.showNotes) : "";
  const hasProgress = episode.started && episode.durationSeconds;
  const progress = hasProgress
    ? Math.min(
        100,
        (episode.positionMs / (episode.durationSeconds! * 1000)) * 100,
      )
    : 0;
  const songId = episode.songId;

  return (
    <li className="py-3 space-y-2" data-testid="podcast-episode">
      <div className="flex flex-col gap-2 sm:flex-row sm:items-start sm:justify-between">
        <div className="min-w-0 space-y-1">
          <div className="flex flex-wrap items-center gap-2">
            <p className="font-medium break-words">{episode.title}</p>
            {episode.played && <Badge variant="secondary">Played</Badge>}
            {episode.started && <Badge variant="outline">Started</Badge>}
            {songId !== null && <Badge variant="outline">Downloaded</Badge>}
            {episode.discarded && (
              <Badge variant="destructive">Discarded</Badge>
            )}
          </div>
          <p className="text-xs text-muted-foreground">
            {[
              date,
              episode.durationSeconds
                ? formatDuration(episode.durationSeconds)
                : null,
            ]
              .filter(Boolean)
              .join(" · ")}
          </p>
          {hasProgress && (
            <div className="flex items-center gap-2 max-w-sm">
              <Progress value={progress} aria-label="Listening progress" />
              <span className="text-xs tabular-nums text-muted-foreground shrink-0">
                {formatDuration(episode.positionMs / 1000)}
              </span>
            </div>
          )}
        </div>

        <div className="flex flex-wrap gap-1 shrink-0">
          {songId !== null ? (
            <Button
              size="sm"
              variant="outline"
              onClick={() =>
                startQueue({
                  sourceType: "other",
                  songIds: [songId],
                  startIndex: 0,
                  startSongId: songId,
                })
              }
            >
              <Play className="w-4 h-4" />
              Play
            </Button>
          ) : (
            <Button
              size="sm"
              variant="outline"
              disabled={fetchMutation.isPending}
              onClick={() => fetchMutation.mutate()}
            >
              {fetchMutation.isPending ? (
                <Loader2 className="w-4 h-4 animate-spin" />
              ) : (
                <Download className="w-4 h-4" />
              )}
              Download
            </Button>
          )}
          <Button
            size="sm"
            variant="ghost"
            disabled={playedMutation.isPending}
            onClick={() => playedMutation.mutate()}
          >
            {episode.played ? <RotateCcw className="w-4 h-4" /> : null}
            {episode.played ? "Mark unplayed" : "Mark played"}
          </Button>
          {!episode.discarded && (
            <Button
              size="sm"
              variant="ghost"
              disabled={discardMutation.isPending}
              onClick={() => discardMutation.mutate()}
            >
              <Trash2 className="w-4 h-4" />
              Discard
            </Button>
          )}
          {notes && (
            <Button
              size="sm"
              variant="ghost"
              aria-expanded={notesOpen}
              onClick={() => setNotesOpen((open) => !open)}
            >
              {notesOpen ? (
                <ChevronUp className="w-4 h-4" />
              ) : (
                <ChevronDown className="w-4 h-4" />
              )}
              Show Notes
            </Button>
          )}
        </div>
      </div>

      {fetchMutation.error && (
        <p className="text-sm text-destructive">
          {fetchMutation.error.message}
        </p>
      )}
      {notesOpen && notes && (
        <p className="text-sm text-muted-foreground whitespace-pre-line max-h-64 overflow-y-auto">
          {notes}
        </p>
      )}
    </li>
  );
}
