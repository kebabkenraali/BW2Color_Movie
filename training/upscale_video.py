# -*- coding: utf-8 -*-
"""Real-ESRGAN (general x4v3, BSD-3-Clause) -videon ylös skaalaus 2x.

Käyttää DirectML:ää (GPU) ja pieniä paloja. x4-mallin ulostulo
alasampellaan puoleen, joten lopputulos on 2x lähde.

Käyttö:
  python upscale_video.py VIDEO --out ULOS [--start S] [--duration S] [--tile 256]
"""
import argparse
import subprocess
import sys
import time
from pathlib import Path

import cv2
import numpy as np
import onnxruntime as ort

FF = r'C:\BW2COLOR\Varita\ffmpeg\bin\ffmpeg.exe'
FP = r'C:\BW2COLOR\Varita\ffmpeg\bin\ffprobe.exe'
MODEL = r'C:\BW2COLOR\Varita\models\realesr_general_x4v3\realesr_general_x4v3.onnx'
PAD = 16


def main():
    p = argparse.ArgumentParser()
    p.add_argument('video')
    p.add_argument('--out', required=True)
    p.add_argument('--start', type=float, default=0.0)
    p.add_argument('--duration', type=float, default=0.0)
    p.add_argument('--tile', type=int, default=256)
    p.add_argument('--crf', type=int, default=14)
    p.add_argument('--no-audio', action='store_true')
    a = p.parse_args()

    sess = ort.InferenceSession(MODEL, providers=['DmlExecutionProvider', 'CPUExecutionProvider'])
    tile = a.tile

    # lukija
    cmd = [FF, '-v', 'error', '-nostdin']
    if a.start > 0:
        cmd += ['-ss', f'{a.start:.3f}']
    cmd += ['-i', a.video, '-map', '0:v:0', '-an', '-sn']
    if a.duration > 0:
        cmd += ['-t', f'{a.duration:.3f}']
    cmd += ['-pix_fmt', 'rgb24', '-f', 'rawvideo', '-']
    reader = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE)

    # kirjoittaja: 2x koko, ääni kopioidaan
    probe = subprocess.run([FP, '-v', 'error', '-select_streams', 'v:0',
                            '-show_entries', 'stream=width,height,r_frame_rate',
                            '-of', 'default=nw=1', a.video], capture_output=True, text=True)
    vals = {}
    for line in probe.stdout.splitlines():
        k, _, v = line.partition('=')
        vals[k] = v
    w, h = int(vals['width']), int(vals['height'])
    step = w if tile == 0 else tile - 2 * PAD
    fps = vals.get('r_frame_rate', '25/1')
    ow, oh = w * 2, h * 2
    wcmd = [FF, '-v', 'error', '-y', '-f', 'rawvideo', '-pix_fmt', 'rgb24',
            '-s', f'{ow}x{oh}', '-r', fps, '-i', '-']
    if a.no_audio:
        wcmd += ['-an', '-c:v', 'libx264', '-preset', 'slow', '-crf', str(a.crf),
                 '-pix_fmt', 'yuv420p', a.out]
    else:
        if a.start > 0:
            wcmd += ['-ss', f'{a.start:.3f}']
        if a.duration > 0:
            wcmd += ['-t', f'{a.duration:.3f}']
        wcmd += ['-i', a.video, '-map', '0:v:0', '-map', '1:a:0?', '-c:a', 'copy',
                 '-c:v', 'libx264', '-preset', 'slow', '-crf', str(a.crf),
                 '-pix_fmt', 'yuv420p', a.out]
    writer = subprocess.Popen(wcmd, stdin=subprocess.PIPE, stderr=subprocess.PIPE)

    n = 0
    t0 = time.time()
    try:
        while True:
            raw = reader.stdout.read(w * h * 3)
            if len(raw) < w * h * 3:
                break
            im = np.frombuffer(raw, dtype=np.uint8).reshape(h, w, 3)
            out = np.zeros((oh, ow, 3), dtype=np.uint8)
            for y0 in range(0, h, step):
                for x0 in range(0, w, step):
                    sw, sh = min(step, w - x0), min(step, h - y0)
                    if tile == 0:
                        tw, th = w + 2 * PAD, h + 2 * PAD
                        ys = np.arange(th) - PAD
                        xs = np.arange(tw) - PAD
                    else:
                        tw, th = tile, tile
                        ys = y0 + np.arange(tile) - PAD
                        xs = x0 + np.arange(tile) - PAD
                    ys = np.where(ys < 0, -ys, np.where(ys >= h, 2 * h - 2 - ys, ys))
                    xs = np.where(xs < 0, -xs, np.where(xs >= w, 2 * w - 2 - xs, xs))
                    t = im[ys[:, None], xs[None, :]].astype(np.float32) / 255.0
                    xin = np.ascontiguousarray(t.transpose(2, 0, 1)[None])
                    y = sess.run(None, {'input': xin})[0][0]
                    # x4 -> x2: 2x2-blokkien keskiarvo
                    dh, dw = th * 2, tw * 2
                    y = y.reshape(3, 2, dh, 2, dw).mean(axis=(1, 3))  # x4 -> x2, kanavat erikseen
                    q = PAD * 2
                    crop = y[:, q:q + 2 * sh, q:q + 2 * sw]
                    out[2*y0:2*y0 + 2*sh, 2*x0:2*x0 + 2*sw] = np.clip(crop.transpose(1, 2, 0) * 255, 0, 255).astype(np.uint8)
            writer.stdin.write(out.tobytes())
            n += 1
            if n % 25 == 0:
                dt = time.time() - t0
                print(f'{n} frames, {n / dt:.2f} fr/s, ~{dt / n * 1000:.0f} ms/frame', flush=True)
    finally:
        reader.stdout.close()
        writer.stdin.close()
        rerr = reader.stderr.read().decode('utf-8', 'ignore')
        werr = writer.stderr.read().decode('utf-8', 'ignore')
        reader.wait()
        writer.wait()
    if rerr.strip():
        print('lukija:', rerr[-400:], file=sys.stderr)
    if werr.strip():
        print('kirjoittaja:', werr[-400:], file=sys.stderr)
    print(f'valmis: {n} frames -> {a.out} ({ow}x{oh}), {time.time() - t0:.0f} s')


if __name__ == '__main__':
    main()