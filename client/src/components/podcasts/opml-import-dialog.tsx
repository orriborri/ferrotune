import { useRef } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Loader2, Upload } from "lucide-react";
import { getClient } from "@/lib/api/client";
import type { OpmlImportStatus } from "@/lib/api/generated/OpmlImportStatus";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";

const STATUS_LABELS: Record<OpmlImportStatus, string> = {
  subscribed: "Subscribed",
  already: "Already subscribed",
  failed: "Failed",
};

interface OpmlImportDialogProps {
  onClose: () => void;
}

export function OpmlImportDialog({ onClose }: OpmlImportDialogProps) {
  const queryClient = useQueryClient();
  const fileInputRef = useRef<HTMLInputElement>(null);

  const importMutation = useMutation({
    mutationFn: async (file: File) => {
      const client = getClient();
      if (!client) throw new Error("Not connected");
      return client.importPodcastOpml(await file.text());
    },
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ["podcasts"] });
    },
  });

  const results = importMutation.data?.results;

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="sm:max-w-lg max-h-[85vh] flex flex-col">
        <DialogHeader>
          <DialogTitle>Import OPML</DialogTitle>
          <DialogDescription>
            Each show is subscribed with Rolling retention (newest 5) and no
            Backlog.
          </DialogDescription>
        </DialogHeader>

        <input
          ref={fileInputRef}
          type="file"
          accept=".opml,.xml,text/xml"
          aria-label="OPML file"
          className="hidden"
          onChange={(event) => {
            const file = event.target.files?.[0];
            event.target.value = "";
            if (file) importMutation.mutate(file);
          }}
        />
        <div className="flex justify-end">
          <Button
            onClick={() => fileInputRef.current?.click()}
            disabled={importMutation.isPending}
          >
            {importMutation.isPending ? (
              <Loader2 className="w-4 h-4 animate-spin" />
            ) : (
              <Upload className="w-4 h-4" />
            )}
            Choose OPML file
          </Button>
        </div>

        {importMutation.error && (
          <p className="text-sm text-destructive">
            {importMutation.error.message}
          </p>
        )}

        {results && results.length === 0 && (
          <p className="text-sm text-muted-foreground">
            The file has no shows.
          </p>
        )}
        {results && results.length > 0 && (
          <ul className="flex-1 min-h-0 overflow-y-auto divide-y border-t">
            {results.map((result) => (
              <li
                key={result.url}
                className="flex items-center gap-3 py-2"
                data-testid="opml-result"
              >
                <div className="min-w-0 flex-1">
                  <p className="text-sm truncate">
                    {result.title ?? result.url}
                  </p>
                  {result.error && (
                    <p className="text-xs text-destructive break-words">
                      {result.error}
                    </p>
                  )}
                </div>
                <Badge
                  variant={
                    result.status === "failed" ? "destructive" : "secondary"
                  }
                >
                  {STATUS_LABELS[result.status]}
                </Badge>
              </li>
            ))}
          </ul>
        )}
      </DialogContent>
    </Dialog>
  );
}
