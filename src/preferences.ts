import { invoke } from "@tauri-apps/api/core";
import { inWords } from "./errors";

type Capability = "page_read" | "page_actions" | "request_control" | "microphone";
type CapabilityName = "page-read" | "page-actions" | "request-control" | "microphone";
type Site = {
  id: string;
  name: string;
  page_read: boolean;
  page_actions: boolean;
  request_control: boolean;
  microphone: boolean;
};
type FeatureSettings = {
  single_instance: boolean;
  content_protection: boolean;
  lumi_3: boolean;
  lumi_locale: string;
  sites: Site[];
};

/** Sent on the window when the look of the panel was changed, so the panel mounts again with it. */
export const LOOK_CHANGED = "casement-lumi-look";

const capabilities: Record<CapabilityName, { key: Capability; label: string }> = {
  "page-read": { key: "page_read", label: "page reading and network metadata" },
  "page-actions": { key: "page_actions", label: "approved page actions" },
  "request-control": { key: "request_control", label: "approved request controls" },
  microphone: { key: "microphone", label: "microphone access" },
};

function onOff(enabled: boolean): string {
  return enabled ? "on" : "off";
}

function settingValue(settings: FeatureSettings, name: string): boolean | undefined {
  if (name === "single-instance") return settings.single_instance;
  if (name === "content-protection") return settings.content_protection;
  if (name === "lumi-3") return settings.lumi_3;
  const [appId, capabilityName, extra] = name.split(".");
  if (!appId || !capabilityName || extra) return undefined;
  const capability = capabilities[capabilityName as CapabilityName];
  const site = settings.sites.find((candidate) => candidate.id === appId);
  return capability && site ? site[capability.key] : undefined;
}

function describe(settings: FeatureSettings): string {
  const lines = [
    "Casement preferences",
    "single-instance: " + onOff(settings.single_instance),
    "content-protection: " + onOff(settings.content_protection) + " (applies to the whole Casement window)",
    "lumi-3: " + onOff(settings.lumi_3) + " (the Lumi 3.0 look of the panel)",
    "language: " + settings.lumi_locale + " (the language of Lumi's panel; /language <en|es|pt-BR>)",
    ...settings.sites.map((site) =>
      site.id + ": page-read " + onOff(site.page_read) + " · page-actions " + onOff(site.page_actions) +
      " · request-control " + onOff(site.request_control) + " · microphone " + onOff(site.microphone),
    ),
    "Use /preference <name> <on|off|status>. Names: single-instance, content-protection, lumi-3, <app-id>.page-read, <app-id>.page-actions, <app-id>.request-control, <app-id>.microphone.",
    "Microphone access also requires Windows microphone privacy permission. A microphone grant never enables the camera.",
  ];
  return lines.join("\n");
}

function usage(): string {
  return "Use /preference <name> <on|off|status>. Actions enable and disable are aliases for on and off. Example: /preference chatgpt.microphone on. Use /preferences to list all settings.";
}

function actionValue(word: string): boolean | "status" | undefined {
  switch (word.toLowerCase()) {
    case "on":
    case "enable":
    case "enabled":
      return true;
    case "off":
    case "disable":
    case "disabled":
      return false;
    case "status":
      return "status";
    default:
      return undefined;
  }
}

function readable(error: unknown): string {
  return inWords(error);
}

async function runPreference(args: string): Promise<string> {
  const words = args.trim().split(/\s+/).filter(Boolean);
  if (words.length !== 2) return usage();
  const [name, actionWord] = words;
  const action = actionValue(actionWord);
  if (action === undefined) return usage();

  try {
    const current = await invoke<FeatureSettings>("preferences_get");
    const value = settingValue(current, name);
    if (value === undefined) return "Unknown preference \"" + name + "\". " + usage();
    if (action === "status") return name + ": " + onOff(value) + ".";
    if (name === "lumi-3") {
      const updated = await invoke<FeatureSettings>("preferences_set_lumi_3", { enabled: action });
      window.dispatchEvent(new Event(LOOK_CHANGED));
      return name + ": " + onOff(action) + ".\n" + describe(updated);
    }
    if (name === "single-instance" || name === "content-protection") {
      const command = name === "single-instance" ? "preferences_set_single_instance" : "preferences_set_content_protection";
      const updated = await invoke<FeatureSettings>(command, { enabled: action });
      return name + ": " + onOff(action) + ".\n" + describe(updated);
    }

    const [appId, capabilityName] = name.split(".");
    const capability = capabilities[capabilityName as CapabilityName];
    const updated = await invoke<FeatureSettings>("preferences_set_site_capability", {
      appId,
      capability: capability.key,
      enabled: action,
    });
    const site = updated.sites.find((candidate) => candidate.id === appId)!;
    return site.name + " " + capability.label + ": " + onOff(action) +
      (capability.key === "microphone" ? ". Windows microphone privacy permission must also allow access." : ".");
  } catch (error) {
    return "I couldn't update " + name + ": " + readable(error);
  }
}

export function preferencesCommands() {
  return [
    {
      name: "preferences",
      aliases: ["preferencias"],
      line: "Lists the global Casement settings and permissions for every site app.",
      usage: "/preferences",
      kind: "action" as const,
      run: async () => {
        try {
          return describe(await invoke<FeatureSettings>("preferences_get"));
        } catch (error) {
          return "I couldn't read preferences: " + readable(error);
        }
      },
    },
    {
      name: "preference",
      aliases: ["preferencia"],
      line: "Reads or changes one setting: on, off, or status. Enable and disable are aliases.",
      usage: "/preference <name> <on|off|status>",
      kind: "action" as const,
      run: runPreference,
    },
    {
      name: "language",
      aliases: ["idioma"],
      line: "Reads or sets the language Lumi's panel is drawn in: en, es or pt-BR.",
      usage: "/language [en|es|pt-BR]",
      kind: "action" as const,
      run: async (args: string) => {
        const locale = args.trim();
        try {
          if (!locale) return "language: " + (await invoke<FeatureSettings>("preferences_get")).lumi_locale + ".";
          const updated = await invoke<FeatureSettings>("preferences_set_lumi_locale", { locale });
          window.dispatchEvent(new Event(LOOK_CHANGED));
          return "language: " + updated.lumi_locale + ".";
        } catch (error) {
          return "I couldn't set the language: " + readable(error);
        }
      },
    },
  ];
}
