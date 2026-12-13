import { useState } from "react";
import { useNavigate } from "react-router-dom";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Loader2, RefreshCw } from "lucide-react";
import { toast } from "sonner";
import { getClient } from "@/lib/api/client";
import type { PodcastSubscriptionInfo } from "@/lib/api/generated/PodcastSubscriptionInfo";
import type { PodcastRetention } from "@/lib/api/generated/PodcastRetention";
import type { UpdatePodcastSubscriptionRequest } from "@/lib/api/generated/UpdatePodcastSubscriptionRequest";
import {
  formatPodcastDate,
  BACKLOG_OPTIONS,
  type BacklogValue,
} from "@/components/podcasts/format";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";

interface SubscriptionSettingsProps {
  subscription: PodcastSubscriptionInfo;
}

/** Each change is one PATCH with only the field that changed. */
export function SubscriptionSettings({
  subscription,
}: SubscriptionSettingsProps) {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [rollingCount, setRollingCount] = useState(
    String(subscription.rollingCount ?? 5),
  );
  const [labelsText, setLabelsText] = useState(subscription.labels.join(", "));
  const [unsubscribeOpen, setUnsubscribeOpen] = useState(false);

  const client = () => {
    const api = getClient();
    if (!api) throw new Error("Not connected");
    return api;
  };
  const refresh = () =>
    queryClient.invalidateQueries({ queryKey: ["podcasts"] });
  const onError = (error: Error) => toast.error(error.message);

  const updateMutation = useMutation({
    mutationFn: (change: Partial<UpdatePodcastSubscriptionRequest>) =>
      client().updatePodcastSubscription(subscription.id, change),
    onSuccess: refresh,
    onError,
  });
  const checkMutation = useMutation({
    mutationFn: () => client().checkPodcastSubscription(subscription.id),
    onSuccess: refresh,
    onError,
  });
  const unsubscribeMutation = useMutation({
    mutationFn: () => client().deletePodcastSubscription(subscription.id),
    onSuccess: () => {
      // Leave the show's page first, so nothing refetches it as it goes.
      navigate("/podcasts");
      queryClient.invalidateQueries({ queryKey: ["podcasts"] });
      toast.success(
        `Unsubscribed from ${subscription.title ?? subscription.url}`,
      );
    },
    onError,
  });

  const retention: PodcastRetention = subscription.retention;
  const newRollingCount = Number(rollingCount);
  const rollingValid =
    Number.isInteger(newRollingCount) && newRollingCount >= 1;
  const labels = labelsText
    .split(",")
    .map((label) => label.trim())
    .filter(Boolean);
  const labelsChanged = labels.join("\n") !== subscription.labels.join("\n");

  const changeRetention = (value: PodcastRetention) => {
    if (value === retention) return;
    updateMutation.mutate(
      value === "rolling"
        ? { retention: value, rollingCount: newRollingCount }
        : { retention: value },
    );
  };

  const commitRollingCount = () => {
    if (!rollingValid || newRollingCount === subscription.rollingCount) return;
    updateMutation.mutate({ rollingCount: newRollingCount });
  };

  const commitLabels = () => {
    if (!labelsChanged) return;
    updateMutation.mutate({ labels });
  };

  const lastChecked = formatPodcastDate(subscription.lastCheckedAt);

  return (
    <section className="space-y-4" aria-label="Subscription settings">
      <div className="grid gap-4 sm:grid-cols-3">
        <div className="space-y-2">
          <Label htmlFor="podcast-subscription-retention">Retention</Label>
          <Select
            value={retention}
            onValueChange={(value) =>
              changeRetention(value as PodcastRetention)
            }
          >
            <SelectTrigger id="podcast-subscription-retention">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="archive">Archive</SelectItem>
              <SelectItem value="rolling">Rolling</SelectItem>
            </SelectContent>
          </Select>
          {retention === "rolling" && (
            <div className="flex items-center gap-2">
              <Label htmlFor="podcast-subscription-rolling">Newest N</Label>
              <Input
                id="podcast-subscription-rolling"
                type="number"
                min={1}
                className="w-24"
                value={rollingCount}
                onChange={(event) => setRollingCount(event.target.value)}
                onBlur={commitRollingCount}
                onKeyDown={(event) => {
                  // Enter blurs, and the blur commits, so a change saves once.
                  if (event.key === "Enter") event.currentTarget.blur();
                }}
              />
              {!rollingValid && (
                <p className="text-xs text-destructive">N must be at least 1</p>
              )}
            </div>
          )}
        </div>

        <div className="space-y-2">
          <Label htmlFor="podcast-subscription-backlog">Backlog</Label>
          <Select
            value={
              subscription.backlogCount === null
                ? "all"
                : String(subscription.backlogCount)
            }
            onValueChange={(value) =>
              updateMutation.mutate({
                backlogCount: value === "all" ? null : Number(value),
              })
            }
          >
            <SelectTrigger id="podcast-subscription-backlog">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {BACKLOG_OPTIONS.map(
                (option: { value: BacklogValue; label: string }) => (
                  <SelectItem key={option.value} value={option.value}>
                    {option.label}
                  </SelectItem>
                ),
              )}
            </SelectContent>
          </Select>
        </div>

        <div className="flex items-center gap-3 sm:pt-6">
          <Switch
            id="podcast-subscription-paused"
            checked={subscription.paused}
            onCheckedChange={(paused) => updateMutation.mutate({ paused })}
          />
          <Label htmlFor="podcast-subscription-paused">Paused</Label>
        </div>
      </div>

      <div className="space-y-2">
        <Label htmlFor="podcast-subscription-labels">Subscription Labels</Label>
        <Input
          id="podcast-subscription-labels"
          placeholder="news, tech"
          value={labelsText}
          onChange={(event) => setLabelsText(event.target.value)}
          onBlur={commitLabels}
          onKeyDown={(event) => {
            if (event.key === "Enter") event.currentTarget.blur();
          }}
        />
        {labels.length > 0 && (
          <div className="flex flex-wrap gap-1">
            {labels.map((label) => (
              <Badge key={label} variant="secondary">
                {label}
              </Badge>
            ))}
          </div>
        )}
      </div>

      <div className="flex flex-wrap items-center gap-3">
        <Button
          variant="outline"
          disabled={checkMutation.isPending}
          onClick={() => checkMutation.mutate()}
        >
          {checkMutation.isPending ? (
            <Loader2 className="w-4 h-4 animate-spin" />
          ) : (
            <RefreshCw className="w-4 h-4" />
          )}
          Check now
        </Button>
        <p className="text-sm text-muted-foreground">
          {lastChecked ? `Last checked ${lastChecked}` : "Not checked yet"}
        </p>
        {subscription.lastError && (
          <p className="text-sm text-destructive">{subscription.lastError}</p>
        )}
      </div>

      <div>
        <Button
          variant="outline"
          className="text-destructive"
          onClick={() => setUnsubscribeOpen(true)}
        >
          Unsubscribe
        </Button>
      </div>

      <AlertDialog open={unsubscribeOpen} onOpenChange={setUnsubscribeOpen}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>
              Unsubscribe from {subscription.title ?? "this show"}?
            </AlertDialogTitle>
            <AlertDialogDescription>
              Unsubscribing discards all your episodes of this show. They leave
              your downloads and stay hidden, and you won&apos;t get new ones.
              Other users keep theirs. To keep what you have and stop new
              episodes, pause the show instead.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <Button
              variant="outline"
              onClick={() => {
                setUnsubscribeOpen(false);
                updateMutation.mutate({ paused: true });
              }}
            >
              Pause instead
            </Button>
            <Button
              variant="destructive"
              disabled={unsubscribeMutation.isPending}
              onClick={() => unsubscribeMutation.mutate()}
            >
              Unsubscribe
            </Button>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </section>
  );
}
