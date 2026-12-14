import { useEffect, useState } from "react";
import { useAtom, useAtomValue } from "jotai";
import { Moon } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { formatDuration } from "@/lib/utils/format";
import { isRemoteControllingAtom } from "@/lib/store/session";
import { sleepTimerAtom } from "@/lib/store/sleep-timer";
import { cn } from "@/lib/utils";

const SLEEP_MINUTES = [5, 15, 30, 45, 60];

/** The current time, refreshed each second while `active`, for a countdown. */
function useNow(active: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    setNow(Date.now());
    const interval = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(interval);
  }, [active]);
  return now;
}

/**
 * Sleep timer: pauses this device after a delay or at the end of the track,
 * fading out over the last 30 seconds. Shows the countdown while it runs.
 */
export function SleepTimerButton({ className }: { className?: string }) {
  const [timer, setTimer] = useAtom(sleepTimerAtom);
  const isRemoteControlling = useAtomValue(isRemoteControllingAtom);
  const [open, setOpen] = useState(false);
  const now = useNow(timer?.kind === "minutes");

  const label =
    timer === null
      ? null
      : timer.kind === "endOfTrack"
        ? "End of track"
        : formatDuration(Math.ceil(Math.max(0, timer.endsAt - now) / 1000));

  const start = (next: NonNullable<typeof timer>) => {
    setOpen(false);
    setTimer(next);
  };

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          variant="ghost"
          size="sm"
          className={cn(
            "h-8 px-2 gap-1.5 text-xs tabular-nums",
            timer && "text-primary hover:text-primary",
            className,
          )}
          aria-label={label ? `Sleep timer, ${label}` : "Sleep timer"}
          title={
            isRemoteControlling
              ? "Controlling another device: the timer pauses it without a fade"
              : "Sleep timer"
          }
        >
          <Moon className="w-4 h-4" />
          {label}
        </Button>
      </PopoverTrigger>
      <PopoverContent side="top" align="end" className="w-auto p-1">
        <div className="flex flex-col">
          {SLEEP_MINUTES.map((minutes) => (
            <Button
              key={minutes}
              variant="ghost"
              size="sm"
              className="justify-start"
              onClick={() =>
                start({
                  kind: "minutes",
                  endsAt: Date.now() + minutes * 60_000,
                })
              }
            >
              {minutes} minutes
            </Button>
          ))}
          <Button
            variant="ghost"
            size="sm"
            className="justify-start"
            disabled={isRemoteControlling}
            title={
              isRemoteControlling
                ? "Not available while controlling another device"
                : undefined
            }
            onClick={() => start({ kind: "endOfTrack" })}
          >
            End of track
          </Button>
          {timer && (
            <Button
              variant="ghost"
              size="sm"
              className="justify-start"
              onClick={() => {
                setOpen(false);
                setTimer(null);
              }}
            >
              Cancel timer
            </Button>
          )}
        </div>
      </PopoverContent>
    </Popover>
  );
}
