import { useState } from "react";
import { Link } from "react-router-dom";
import { useAtomValue } from "jotai";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Loader2, Podcast, Search } from "lucide-react";
import { toast } from "sonner";
import { getClient } from "@/lib/api/client";
import { serverConnectionAtom } from "@/lib/store/auth";
import { useDebounce } from "@/lib/hooks/use-debounce";
import type { PodcastSubscriptionInfo } from "@/lib/api/generated/PodcastSubscriptionInfo";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { formatPodcastDate } from "@/components/podcasts/format";

interface PodcastSearchProps {
  subscriptions: PodcastSubscriptionInfo[];
}

/** Searches Show Notes of the caller's Subscriptions, and people when Podcast Index is configured. */
export function PodcastSearch({ subscriptions }: PodcastSearchProps) {
  const queryClient = useQueryClient();
  const serverConnection = useAtomValue(serverConnectionAtom);
  const [input, setInput] = useState("");
  const term = useDebounce(input.trim(), 300);

  const { data: features } = useQuery({
    queryKey: ["serverFeatures", serverConnection?.serverUrl ?? "local"],
    queryFn: async () => {
      const client = getClient();
      if (!client) throw new Error("Not connected");
      return client.getFeatures();
    },
    retry: false,
    staleTime: Number.POSITIVE_INFINITY,
  });
  const personSearch = features?.podcastPersonSearch ?? false;

  const episodes = useQuery({
    queryKey: ["podcasts", "search", term],
    queryFn: async () => {
      const client = getClient();
      if (!client) throw new Error("Not connected");
      return client.searchPodcastEpisodes(term);
    },
    enabled: term !== "",
    retry: false,
  });

  const people = useQuery({
    queryKey: ["podcasts", "people", term],
    queryFn: async () => {
      const client = getClient();
      if (!client) throw new Error("Not connected");
      return client.searchPodcastPeople(term);
    },
    enabled: term !== "" && personSearch,
    retry: false,
  });

  const subscribeMutation = useMutation({
    mutationFn: async (url: string) => {
      const client = getClient();
      if (!client) throw new Error("Not connected");
      // The same defaults as the Add show dialog.
      return client.createPodcastSubscription({
        url,
        retention: "rolling",
        rollingCount: 5,
        backlogCount: 1,
        labels: [],
      });
    },
    onSuccess: (subscription) => {
      queryClient.invalidateQueries({ queryKey: ["podcasts"] });
      toast.success(`Subscribed to ${subscription.title ?? subscription.url}`);
    },
    onError: (error) => toast.error(error.message),
  });

  const episodeResults = (
    <div className="space-y-2">
      {episodes.isPending && term !== "" && (
        <div className="flex items-center gap-2 text-sm text-muted-foreground">
          <Loader2 className="w-4 h-4 animate-spin" />
          Searching...
        </div>
      )}
      {episodes.error && (
        <p className="text-sm text-destructive">{episodes.error.message}</p>
      )}
      {episodes.data?.length === 0 && (
        <p className="text-sm text-muted-foreground">
          No episodes match “{term}”
        </p>
      )}
      {episodes.data && episodes.data.length > 0 && (
        <ul className="divide-y divide-border">
          {episodes.data.map((episode) => {
            const show = subscriptions.find(
              (item) => item.id === episode.subscriptionId,
            );
            const date = formatPodcastDate(episode.publishedAt);
            return (
              <li key={episode.id} className="py-2">
                <Link
                  to={`/podcasts/${episode.subscriptionId}`}
                  className="block hover:underline"
                >
                  <p className="font-medium break-words">{episode.title}</p>
                  <p className="text-xs text-muted-foreground">
                    {[show?.title, date].filter(Boolean).join(" · ")}
                  </p>
                </Link>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );

  const peopleResults = (
    <div className="space-y-2">
      {people.isPending && term !== "" && (
        <div className="flex items-center gap-2 text-sm text-muted-foreground">
          <Loader2 className="w-4 h-4 animate-spin" />
          Searching...
        </div>
      )}
      {people.error && (
        <p className="text-sm text-destructive">{people.error.message}</p>
      )}
      {people.data?.length === 0 && (
        <p className="text-sm text-muted-foreground">
          No episodes feature “{term}”
        </p>
      )}
      {people.data && people.data.length > 0 && (
        <ul className="divide-y divide-border">
          {people.data.map((person) => {
            const subscribed = subscriptions.some(
              (item) => item.url === person.feedUrl,
            );
            const pending =
              subscribeMutation.isPending &&
              subscribeMutation.variables === person.feedUrl;
            return (
              <li
                key={`${person.feedUrl}-${person.episodeTitle}`}
                className="flex items-center gap-3 py-2"
              >
                <div className="min-w-0 flex-1">
                  <p className="font-medium break-words">
                    {person.episodeTitle}
                  </p>
                  <p className="text-xs text-muted-foreground">
                    {[person.feedTitle, formatPodcastDate(person.published)]
                      .filter(Boolean)
                      .join(" · ")}
                  </p>
                </div>
                {subscribed ? (
                  <Badge variant="secondary">Subscribed</Badge>
                ) : (
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={subscribeMutation.isPending}
                    onClick={() => subscribeMutation.mutate(person.feedUrl)}
                  >
                    {pending ? (
                      <Loader2 className="w-4 h-4 animate-spin" />
                    ) : (
                      <Podcast className="w-4 h-4" />
                    )}
                    Subscribe to show
                  </Button>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );

  return (
    <div className="space-y-4">
      <div className="relative max-w-xl">
        <Search className="absolute left-3 top-1/2 -translate-y-1/2 w-4 h-4 text-muted-foreground" />
        <Input
          type="search"
          className="pl-9"
          placeholder="Search episode notes"
          aria-label="Search podcasts"
          value={input}
          onChange={(event) => setInput(event.target.value)}
        />
      </div>
      {term !== "" &&
        (personSearch ? (
          <Tabs defaultValue="episodes">
            <TabsList>
              <TabsTrigger value="episodes">Episodes</TabsTrigger>
              <TabsTrigger value="people">People</TabsTrigger>
            </TabsList>
            <TabsContent value="episodes">{episodeResults}</TabsContent>
            <TabsContent value="people">{peopleResults}</TabsContent>
          </Tabs>
        ) : (
          episodeResults
        ))}
    </div>
  );
}
