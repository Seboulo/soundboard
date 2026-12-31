import { useCallback, useEffect, useState } from "react";
import { engine, onEngine, type PlayingStatus, type Snapshot, type Sound } from "./engine";
import { Pad } from "./components/Pad";
import { OutputPicker } from "./components/OutputPicker";

/** Le prototype montre trois emplacements de son. */
const SLOTS = 3;

export function App() {
  const [snap, setSnap] = useState<Snapshot | null>(null);
  const [playing, setPlaying] = useState<PlayingStatus[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  // Toute erreur du moteur s'affiche en bas, au lieu de disparaître.
  const run = useCallback(async <T,>(job: () => Promise<T>): Promise<T | undefined> => {
    try {
      setError(null);
      const res = await job();
      if (res && typeof res === "object" && "config" in res) setSnap(res as unknown as Snapshot);
      return res;
    } catch (e) {
      setError(String(e));
      return undefined;
    }
  }, []);

  useEffect(() => {
    run(engine.getState);
    return onEngine({
      snapshot: setSnap,
      stateChanged: () => run(engine.getState),
      playing: setPlaying,
    });
  }, [run]);

  useEffect(() => {
    if (!notice) return;
    const t = setTimeout(() => setNotice(null), 3500);
    return () => clearTimeout(t);
  }, [notice]);

  if (!snap) {
    return <div className="loading">{error ? `Le moteur ne répond pas : ${error}` : "Chargement…"}</div>;
  }

  const sounds = snap.config.sounds.slice(0, SLOTS);
  const empty = SLOTS - sounds.length;
  const playingNow = playing.find((p) => sounds.some((s) => s.id === p.id));

  const setHotkey = (sound: Sound, hotkey: string | null) =>
    run(() => engine.updateSound({ ...sound, hotkey }, hotkey !== null)).then(
      (res) => res && setNotice(hotkey ? `« ${sound.name} » a son raccourci.` : `Raccourci de « ${sound.name} » enlevé.`),
    );

  return (
    <div className="app">
      <header className="top">
        <div className="logo">
          Pads <span className="tag">prototype React</span>
        </div>
        <span className="version">moteur {snap.version}</span>
      </header>

      <main>
        <section className="pads" aria-label="Sons">
          {sounds.map((s) => (
            <Pad
              key={s.id}
              sound={s}
              status={playing.find((p) => p.id === s.id)}
              missing={snap.missing.includes(s.id)}
              onPlay={() => run(() => engine.play(s.id))}
              onHotkey={(hk) => setHotkey(s, hk)}
              onRefused={setError}
            />
          ))}
          {Array.from({ length: empty }, (_, i) => (
            <button key={`vide-${i}`} className="pad pad-empty" onClick={() => run(engine.pickSounds)}>
              <span className="plus">+</span>
              <span>Choisir un son</span>
            </button>
          ))}
        </section>

        <OutputPicker
          devices={snap.devices}
          settings={snap.config.settings}
          onChange={(settings) => run(() => engine.updateSettings(settings)).then((r) => r && setNotice("Sortie audio changée."))}
          onRefresh={() => run(engine.refreshDevices)}
        />

        {snap.warnings.length > 0 && (
          <ul className="warnings">
            {snap.warnings.map((w) => (
              <li key={w}>{w}</li>
            ))}
          </ul>
        )}
      </main>

      <footer className="dock">
        <div className="now">
          {playingNow ? (
            <>
              <span className="live" />
              {sounds.find((s) => s.id === playingNow.id)?.name}
            </>
          ) : (
            <span className="muted">Rien ne joue</span>
          )}
        </div>
        {error && <div className="error" role="alert">{error}</div>}
        {!error && notice && <div className="notice">{notice}</div>}
        <button className="stop" onClick={() => run(engine.stopAll)} disabled={playing.length === 0}>
          Tout arrêter
        </button>
      </footer>
    </div>
  );
}
