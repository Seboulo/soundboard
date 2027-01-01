# Enregistre la sortie du câble, et compte les trous de l'enregistreur lui-même.
import json, sys, time, wave
import numpy as np, sounddevice as sd
out, seconds = sys.argv[1], float(sys.argv[2])
apis = {i: a["name"] for i, a in enumerate(sd.query_hostapis())}
dev = next(i for i, d in enumerate(sd.query_devices()) if d["max_input_channels"] and "CABLE Output" in d["name"] and "WASAPI" in apis[d["hostapi"]])
rate = int(sd.query_devices(dev)["default_samplerate"])
parts, lost = [], []
def cb(data, frames, t, status):
    if status: lost.append(str(status))
    parts.append(data[:, 0].copy())
with sd.InputStream(device=dev, samplerate=rate, channels=sd.query_devices(dev)["max_input_channels"], dtype="float32", latency="high", callback=cb):
    time.sleep(seconds)
x = np.concatenate(parts)
import struct
body = x.astype("<f4").tobytes()
with open(out, "wb") as f:
    f.write(b"RIFF" + struct.pack("<I", 36 + len(body)) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 3, 1, rate, rate * 4, 4, 32) + b"data" + struct.pack("<I", len(body)) + body)
print(json.dumps({"trous_enregistreur": len(lost), "frequence": rate}))
