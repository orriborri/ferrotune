import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Loader2, Podcast, Search } from "lucide-react";
import { toast } from "sonner";
import { getClient } from "@/lib/api/client";
import type { CreatePodcastSubscriptionRequest } from "@/lib/api/generated/CreatePodcastSubscriptionRequest";
import type { PodcastRetention } from "@/lib/api/generated/PodcastRetention";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { CoverImage } from "@/components/shared/cover-image";

const BACKLOG_OPTIONS = [
  { value: "0", label: "None" },
  { value: "1", label: "Newest 1" },
  { value: "5", label: "Newest 5" },
  { value: "all", label: "All" },
] as const;

const RETENTION_HINTS: Record<PodcastRetention, string> = {
  archive: "every new episode",
  rolling: "the newest N",
};

/** A pasted link (RSS, Apple Podcasts, Yle Areena) subscribes directly; anything else searches. */
const SHOW_LINK_PATTERN = /^https?:\/\/\S+$/i;

interface AddShowDialogProps {
  onClose: () => void;
}

export function AddShowDialog({ onClose }: AddShowDialogProps) {
  const queryClient = useQueryClient();
  const [input, setInput] = useState("");
  const [searchTerm, setSearchTerm] = useState("");
  const [retention, setRetention] = useState<PodcastRetention>("rolling");
  const [rollingCount, setRollingCount] = useState("5");
  const [backlog, setBacklog] =
    useState<(typeof BACKLOG_OPTIONS)[number]["value"]>("1");

  const rollingValid =
    retention === "archive" ||
    (Number.isInteger(Number(rollingCount)) && Number(rollingCount) >= 1);
  const options: Omit<CreatePodcastSubscriptionRequest, "url"> = {
    retention,
    rollingCount: retention === "rolling" ? Number(rollingCount) : null,
    backlogCount: backlog === "all" ? null : Number(backlog),
    labels: [],
  };
  const trimmed = input.trim();
  const isShowLink = SHOW_LINK_PATTERN.test(trimmed);

  const subscribeMutation = useMutation({
    mutationFn: async (request: CreatePodcastSubscriptionRequest) => {
      const client = getClient();
      if (!client) throw new Error("Not connected");
      return client.createPodcastSubscription(request);
    },
    onSuccess: (subscription) => {
      queryClient.invalidateQueries({ queryKey: ["podcasts"] });
      toast.success(`Subscribed to ${subscription.title ?? subscription.url}`);
      onClose();
    },
  });

  const searchQuery = useQuery({
    queryKey: ["podcasts", "directory", searchTerm],
    queryFn: async () => {
      const client = getClient();
      if (!client) throw new Error("Not connected");
      return client.searchPodcastDirectory(searchTerm);
    },
    enabled: searchTerm !== "",
    retry: false,
  });

  const handleInputChange = (value: string) => {
    setInput(value);
    subscribeMutation.reset();
  };

  const handleSubmit = (event: React.FormEvent) => {
    event.preventDefault();
    if (!trimmed || !rollingValid) return;
    if (isShowLink) {
      subscribeMutation.mutate({ url: trimmed, ...options });
    } else {
      subscribeMutation.reset();
      setSearchTerm(trimmed);
    }
  };

  const error = subscribeMutation.error ?? searchQuery.error;

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="sm:max-w-lg max-h-[85vh] flex flex-col">
        <DialogHeader>
          <DialogTitle>Add show</DialogTitle>
          <DialogDescription>
            Paste a show link, or search the Podcast Directory by name.
          </DialogDescription>
        </DialogHeader>

        <form onSubmit={handleSubmit} className="flex gap-2">
          <Input
            autoFocus
            placeholder="Show link or name"
            value={input}
            onChange={(event) => handleInputChange(event.target.value)}
            aria-label="Show link or name"
          />
          <Button
            type="submit"
            disabled={!trimmed || !rollingValid || subscribeMutation.isPending}
          >
            {isShowLink ? "Subscribe" : <Search className="w-4 h-4" />}
            {!isShowLink && <span className="sr-only">Search</span>}
          </Button>
        </form>

        <div className="grid grid-cols-2 gap-3">
          <div className="space-y-2">
            <Label htmlFor="podcast-retention">Retention</Label>
            <Select
              value={retention}
              onValueChange={(value) => setRetention(value as PodcastRetention)}
            >
              <SelectTrigger id="podcast-retention">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="archive">Archive</SelectItem>
                <SelectItem value="rolling">Rolling</SelectItem>
              </SelectContent>
            </Select>
            <p className="text-xs text-muted-foreground">
              Keeps {RETENTION_HINTS[retention]}
            </p>
          </div>
          <div className="space-y-2">
            <Label htmlFor="podcast-backlog">Backlog</Label>
            <Select
              value={backlog}
              onValueChange={(value) =>
                setBacklog(value as (typeof BACKLOG_OPTIONS)[number]["value"])
              }
            >
              <SelectTrigger id="podcast-backlog">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {BACKLOG_OPTIONS.map((option) => (
                  <SelectItem key={option.value} value={option.value}>
                    {option.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
        </div>
        {retention === "rolling" && (
          <div className="flex items-center gap-2">
            <Label htmlFor="rollingCount">Newest N</Label>
            <Input
              id="rollingCount"
              type="number"
              min={1}
              className="w-24"
              value={rollingCount}
              onChange={(event) => setRollingCount(event.target.value)}
            />
            {!rollingValid && (
              <p className="text-xs text-destructive">N must be at least 1</p>
            )}
          </div>
        )}
        <p className="text-xs text-muted-foreground">
          Backlog is how many episodes already published are downloaded now.
        </p>

        {error && <p className="text-sm text-destructive">{error.message}</p>}

        {searchTerm !== "" && (
          <div className="flex-1 min-h-0 overflow-y-auto space-y-2 border-t pt-3">
            {searchQuery.isPending && (
              <div className="flex items-center gap-2 text-sm text-muted-foreground">
                <Loader2 className="w-4 h-4 animate-spin" />
                Searching...
              </div>
            )}
            {searchQuery.data?.length === 0 && (
              <p className="text-sm text-muted-foreground">
                No shows match “{searchTerm}”
              </p>
            )}
            {searchQuery.data?.map((show) => {
              const pending =
                subscribeMutation.isPending &&
                subscribeMutation.variables?.url === show.feedUrl;
              return (
                <div key={show.feedUrl} className="flex items-center gap-3">
                  <CoverImage
                    src={show.artworkUrl}
                    alt={show.title}
                    type="playlist"
                    size="md"
                    className="rounded-md shrink-0"
                  />
                  <div className="min-w-0 flex-1">
                    <p className="text-sm font-medium truncate">{show.title}</p>
                    {show.author && (
                      <p className="text-xs text-muted-foreground truncate">
                        {show.author}
                      </p>
                    )}
                  </div>
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={!rollingValid || subscribeMutation.isPending}
                    onClick={() =>
                      subscribeMutation.mutate({
                        url: show.feedUrl,
                        ...options,
                      })
                    }
                  >
                    {pending ? (
                      <Loader2 className="w-4 h-4 animate-spin" />
                    ) : (
                      <Podcast className="w-4 h-4" />
                    )}
                    Subscribe
                  </Button>
                </div>
              );
            })}
          </div>
        )}
      </DialogContent>
    </Dialog>
  );
}
