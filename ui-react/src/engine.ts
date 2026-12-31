// Pont vers le moteur Rust existant (src-tauri). Aucune commande nouvelle :
// le prototype appelle les mêmes commandes que l'interface actuelle (ui/app.js).
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

/** Un son, tel que renvoyé par le moteur. Seuls les champs utilisés ici sont typés ;
 *  les autres sont gardés tels quels et renvoyés intacts à `update_sound`. */
export interface Sound {
  id: string;
  name: string;
  hotkey: string | null;
  volume: number;
  color: string;
  emoji: string | null;
  analysis?: { duration_ms?: number } | null;
  [other: string]: unknown;
}

export interface Settings {
  /** Sortie où tu t'entends (casque). null = sortie par défaut de Windows. */
  monitor_device: string | null;
  /** Sortie vers Discord (le câble virtuel). */
  virtual_device: string | null;
  [other: string]: unknown;
}

export interface DeviceList {
  outputs: string[];
  inputs: string[];
  default_output: string | null;
  default_input: string | null;
  vb_cable: string | null;
}

export interface Snapshot {
  config: { sounds: Sound[]; settings: Settings; [other: string]: unknown };
  devices: DeviceList;
  warnings: string[];
  version: string;
  missing: string[];
  rev: number;
}

export interface PlayingStatus {
  id: string;
  elapsed_ms: number;
  duration_ms: number | null;
  looping: boolean;
}

export const engine = {
  getState: () => invoke<Snapshot>("get_state"),
  refreshDevices: () => invoke<Snapshot>("refresh_devices"),
  pickSounds: () => invoke<Snapshot>("pick_sounds"),
  /** Joue le son, ou l'arrête s'il joue déjà. */
  play: (id: string) => invoke("play_sound", { id }),
  stopAll: () => invoke("stop_all"),
  updateSound: (sound: Sound, takeHotkey = false) =>
    invoke<Snapshot>("update_sound", { sound, takeHotkey }),
  updateSettings: (settings: Settings) =>
    invoke<Snapshot>("update_settings", { settings, takeHotkeys: null }),
};

/** Écoute les événements du moteur ; renvoie une fonction qui arrête tout. */
export function onEngine(handlers: {
  snapshot: (s: Snapshot) => void;
  stateChanged: () => void;
  playing: (p: PlayingStatus[]) => void;
}): () => void {
  const pending: Promise<UnlistenFn>[] = [
    listen<Snapshot>("snapshot", (e) => handlers.snapshot(e.payload)),
    listen("state-changed", () => handlers.stateChanged()),
    listen<PlayingStatus[]>("playing", (e) => handlers.playing(e.payload ?? [])),
    listen("stopped", () => handlers.playing([])),
  ];
  return () => pending.forEach((p) => p.then((off) => off()));
}
