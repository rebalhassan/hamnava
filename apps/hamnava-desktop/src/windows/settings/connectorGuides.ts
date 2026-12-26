import type { ConnectFailure } from "../../bridge/coreCommands";

/** What the page says about one app. Keyed by the id the backend sends. */
export interface ConnectorGuide {
  description: string;
  note?: string;
  /** Shown while connecting. */
  waiting: string;
  /** What to do when the app on this computer does not answer. */
  steps?: readonly string[];
  /** Text worth copying while following the steps. */
  copy?: string;
  /** A page that helps with the steps, by its `open_help_link` key. */
  link?: { key: string; label: string };
}

export const CONNECTOR_GUIDES: Readonly<Record<string, ConnectorGuide>> = {
  notion: {
    description: "Search, read and edit your pages",
    waiting: "Finish signing in with your browser.",
  },
  fusion: {
    description: "Inspect and change your open design",
    waiting: "Looking for Fusion…",
    steps: ["Open Fusion.", "Go to Preferences > General > API.", "Tick Fusion MCP Server."],
  },
  anki: {
    description: "Find and add flashcards",
    note: "Made by the Anki community, not by Anki.",
    waiting: "Looking for Anki…",
    steps: [
      "In Anki, choose Tools > Add-ons > Get Add-ons.",
      "Paste 124672614.",
      "Restart Anki and keep it open.",
    ],
    copy: "124672614",
    link: { key: "anki_addon", label: "Open the add-on page" },
  },
};

/** One plain sentence for a failure, or null when there is nothing to say. */
export function failureText(failure: unknown, name: string): string | null {
  switch (failure as ConnectFailure) {
    case "cancelled":
      return null;
    case "not_reachable":
      return `${name} didn't answer. To connect it:`;
    case "offline":
      return `Couldn't reach ${name}. Check your internet connection.`;
    case "denied":
    case "timed_out":
      return "Sign-in wasn't finished. Try again.";
    case "unsupported":
      return `This version of ${name} isn't supported yet.`;
    case "not_saved":
      return "Couldn't save your sign-in. Is the system keychain unlocked?";
    case "busy":
      return "Finish connecting the other app first.";
    default:
      return `Couldn't connect ${name}. Try again.`;
  }
}
