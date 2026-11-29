# -*- coding: utf-8 -*-
"""Residuaalinen korjausmalli -> ONNX.

Syöte 'lab' [N,7,H,W]:
  0 = L/100, 1 = a_väärä/100, 2 = b_väärä/100,
  3 = mask_iho, 4 = mask_lämpimät, 5 = mask_puu, 6 = mask_univormu/lippu
Ulos 'delta' [N,2,H,W] = tanh-ulostulo; lopullinen korjaus = delta * 15 Lab-yksikköä.

Käyttö: python vie_korjaus.py PAINOT.pt ULOS.onnx
"""
import sys
from pathlib import Path

import numpy as np
import onnxruntime as ort
import torch

sys.path.insert(0, str(Path(__file__).parent))
from korjausmalli_kouluta import KorjausUNet  # noqa: E402


def main():
    painot, ulos = sys.argv[1], Path(sys.argv[2])
    m = KorjausUNet()
    m.load_state_dict(torch.load(painot, map_location="cpu", weights_only=True))
    m.eval()
    x = torch.rand(1, 7, 288, 512)
    with torch.inference_mode():
        y = m(x).numpy()
    ulos.parent.mkdir(parents=True, exist_ok=True)
    torch.onnx.export(m, (x,), str(ulos), input_names=["lab"], output_names=["delta"], opset_version=17,
                      dynamic_axes={"lab": {0: "n", 2: "h", 3: "w"}, "delta": {0: "n", 2: "h", 3: "w"}}, dynamo=False)
    s = ort.InferenceSession(str(ulos), providers=["CPUExecutionProvider"])
    for h, w in [(288, 512), (400, 704)]:
        x = np.random.rand(1, 7, h, w).astype(np.float32)
        yo = s.run(None, {"lab": x})[0]
        with torch.inference_mode():
            yt = m(torch.from_numpy(x)).numpy()
        print(f"{h}x{w}: ero max {np.abs(yo - yt).max():.5f}")
    print(f"{ulos}: {ulos.stat().st_size / 2**20:.1f} Mt")


if __name__ == "__main__":
    main()
