import { useEffect, useState } from "react";
import type { PlayingStatus, Sound } from "../engine";
import { blocksTyping, hotkeyFromEvent, hotkeyLabel, TYPING_MSG } from "../hotkey";

interface Props {
  sound: Sound;
  status?: PlayingStatus;
  missing: boolean;
  onPlay: () => void;
  /** Nouveau raccourci, ou null pour l'enlever. */
  onHotkey: (hotkey: string | null) => void;
  onRefused: (msg: string) => void;
}

function seconds(ms: number) {
  const s = Math.max(0, Math.ceil(ms / 1000));
  return s >= 60 ? `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}` : `${s} s`;
}

export function Pad({ sound, status, missing, onPlay, onHotkey, onRefused }: Props) {
  const [capturing, setCapturing] = useState(false);

  // Raccourci : la touche suivante (avec Ctrl/Alt si c'est une lettre) devient le raccourci.
  useEffect(() => {
    if (!capturing) return;
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") return setCapturing(false);
      if ((e.key === "Backspace" || e.key === "Delete") && !e.ctrlKey && !e.altKey) {
        setCapturing(false);
        return onHotkey(null);
      }
      const hk = hotkeyFromEvent(e);
      if (!hk) return; // Ctrl/Maj/Alt seul : on attend la vraie touche.
      if (blocksTyping(e)) return onRefused(TYPING_MSG);
      setCapturing(false);
      onHotkey(hk);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [capturing, onHotkey, onRefused]);

  const duration = status?.duration_ms ?? sound.analysis?.duration_ms ?? null;
  const progress = status && status.duration_ms ? Math.min(1, status.elapsed_ms / status.duration_ms) : 0;
  const left = status && duration ? duration - status.elapsed_ms : duration;

  return (
    <div className={`pad${status ? " playing" : ""}${missing ? " missing" : ""}`}>
      <button className="pad-main" onClick={onPlay} disabled={missing} title={status ? "Arrêter" : "Jouer"}>
        <span className="pad-emoji" aria-hidden>
          {sound.emoji || "🔊"}
        </span>
        <span className="pad-name">{sound.name}</span>
        <span className="pad-time">
          {missing ? "Fichier introuvable" : left != null ? (status?.looping ? "en boucle" : seconds(left)) : ""}
        </span>
        {status && <span className="pad-progress" style={{ transform: `scaleX(${progress})` }} />}
      </button>
      <button
        className={`pad-key${capturing ? " capturing" : ""}`}
        onClick={() => setCapturing((c) => !c)}
        title="Clique, puis appuie sur la touche voulue. Échap annule, Retour arrière enlève."
      >
        {capturing ? "Appuie sur une touche…" : sound.hotkey ? hotkeyLabel(sound.hotkey) : "+ Raccourci"}
      </button>
    </div>
  );
}
