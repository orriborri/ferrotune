import { useState } from "react";
import { useQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import { motion } from "motion/react";
import { ExternalLink, Loader2, Podcast } from "lucide-react";
import { toast } from "sonner";
import { getClient } from "@/lib/api/client";
import { useAuth } from "@/lib/hooks/use-auth";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";

export function PodcastIndexCard() {
  const { isReady } = useAuth({ redirectToLogin: false });
  const queryClient = useQueryClient();
  const [apiKey, setApiKey] = useState("");
  const [apiSecret, setApiSecret] = useState("");
  const [configLoaded, setConfigLoaded] = useState(false);

  const { isLoading: configLoading } = useQuery({
    queryKey: ["podcastIndexConfig"],
    queryFn: async () => {
      const client = getClient();
      if (!client) throw new Error("Not connected");
      return client.getPodcastIndexConfig();
    },
    enabled: isReady,
    select: (data) => {
      if (!configLoaded) {
        setApiKey(data.apiKey);
        setApiSecret(data.apiSecret);
        setConfigLoaded(true);
      }
      return data;
    },
  });

  const saveConfigMutation = useMutation({
    mutationFn: async () => {
      const client = getClient();
      if (!client) throw new Error("Not connected");
      return client.savePodcastIndexConfig(apiKey, apiSecret);
    },
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ["podcastIndexConfig"] });
      queryClient.invalidateQueries({
        queryKey: ["podcasts", "subscriptions"],
      });
      toast.success("Podcast Index credentials saved");
    },
    onError: (error) => toast.error(error.message),
  });

  return (
    <motion.div
      initial={{ opacity: 0, y: 20 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{ delay: 0.34 }}
    >
      <Card>
        <CardHeader>
          <CardTitle className="flex items-center gap-2">
            <Podcast className="w-5 h-5" />
            Podcast Index
          </CardTitle>
          <CardDescription>
            A free{" "}
            <a
              href="https://api.podcastindex.org"
              target="_blank"
              rel="noopener noreferrer"
              className="underline underline-offset-2"
            >
              api.podcastindex.org
            </a>{" "}
            key enables better show search and people search in the Podcast
            Directory.
          </CardDescription>
        </CardHeader>
        <CardContent className="space-y-4">
          <div className="space-y-3">
            <div className="space-y-1.5">
              <Label
                htmlFor="podcastindex-api-key"
                className="text-sm font-medium"
              >
                API Key
              </Label>
              <Input
                id="podcastindex-api-key"
                type="text"
                value={apiKey}
                onChange={(e) => setApiKey(e.target.value)}
                placeholder="Your Podcast Index API key"
                disabled={configLoading}
              />
            </div>
            <div className="space-y-1.5">
              <Label
                htmlFor="podcastindex-api-secret"
                className="text-sm font-medium"
              >
                API Secret
              </Label>
              <Input
                id="podcastindex-api-secret"
                type="password"
                value={apiSecret}
                onChange={(e) => setApiSecret(e.target.value)}
                placeholder="Your Podcast Index API secret"
                disabled={configLoading}
              />
            </div>
            <div className="flex items-center gap-2">
              <Button
                size="sm"
                onClick={() => saveConfigMutation.mutate()}
                disabled={
                  saveConfigMutation.isPending || !apiKey !== !apiSecret
                }
              >
                {saveConfigMutation.isPending ? (
                  <Loader2 className="w-4 h-4 animate-spin mr-1.5" />
                ) : null}
                Save Credentials
              </Button>
              <Button variant="outline" size="sm" asChild>
                <a
                  href="https://api.podcastindex.org"
                  target="_blank"
                  rel="noopener noreferrer"
                  className="gap-1.5"
                >
                  Get API Key
                  <ExternalLink className="w-3.5 h-3.5" />
                </a>
              </Button>
            </div>
          </div>
        </CardContent>
      </Card>
    </motion.div>
  );
}
