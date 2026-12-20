# Ícone do Photo Booth do WacOS, desenhado aqui (nada da arte da Apple): o "squircle" do macOS com uma tira de fotos
# de cabine inclinada (três quadros com um rosto sorrindo) e a lente redonda de uma câmera por cima.
#   icones\sequoia\Photo Booth.png: fundo vermelho-cereja em degradê, sombra embaixo (como os ícones do Sequoia)
#   icones\tahoe\Photo Booth.png:   fundo claro do macOS 26, a tira e a lente com o brilho de vidro
# Rode: python -I tools\icone-photobooth.py
import os
import numpy as np
from PIL import Image, ImageDraw, ImageFilter

RAIZ = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), 'icones')
L = 1024  # desenha grande e reduz para 512


def squircle(lado, margem, n=5.0):
    """máscara do squircle (superelipse) num quadro `lado`, com `margem` de cada lado"""
    r = (lado - 2 * margem) / 2.0
    y, x = np.mgrid[0:lado, 0:lado].astype(np.float32) + 0.5
    c = lado / 2.0
    # 4x de amostras por pixel para a borda lisa
    m = np.zeros((lado, lado), np.float32)
    for dy in (-0.25, 0.25):
        for dx in (-0.25, 0.25):
            v = np.abs((x + dx - c) / r) ** n + np.abs((y + dy - c) / r) ** n
            m += (v <= 1.0)
    return Image.fromarray((m / 4.0 * 255).astype(np.uint8), 'L')


def degrade(lado, cima, baixo):
    t = np.linspace(0.0, 1.0, lado, dtype=np.float32)[:, None, None]
    a, b = np.array(cima, np.float32), np.array(baixo, np.float32)
    g = a + (b - a) * t
    g = np.repeat(g, lado, axis=1)
    return Image.fromarray(np.clip(g, 0, 255).astype(np.uint8), 'RGB')


def tira():
    """a tira de fotos (três quadros) num RGBA próprio, ainda reta"""
    w, h = 300, 28 + 3 * 228
    im = Image.new('RGBA', (w, h), (0, 0, 0, 0))
    ImageDraw.Draw(im).rounded_rectangle((0, 0, w - 1, h - 1), radius=26, fill=(250, 250, 247, 255))
    ceus = [((120, 190, 245), (70, 140, 220)), ((255, 205, 120), (245, 150, 80)), ((170, 225, 170), (90, 175, 120))]
    fw, fh = w - 56, 200
    for k in range(3):
        q = degrade(fh, ceus[k][0], ceus[k][1]).resize((fw, fh)).convert('RGBA')
        d = ImageDraw.Draw(q)
        # o rosto: ombros e cabeça, olhos e sorriso (o que passa do quadro fica de fora)
        cx, cy = fw // 2 + (k - 1) * 12, 96
        d.ellipse((cx - 100, fh - 52, cx + 100, fh + 130), fill=(255, 255, 255, 235))
        d.ellipse((cx - 46, cy - 54, cx + 46, cy + 46), fill=(255, 236, 214, 255))
        d.ellipse((cx - 21, cy - 12, cx - 9, cy + 2), fill=(60, 45, 40, 255))
        d.ellipse((cx + 9, cy - 12, cx + 21, cy + 2), fill=(60, 45, 40, 255))
        d.arc((cx - 24, cy - 6, cx + 24, cy + 30), start=20, end=160, fill=(200, 70, 80, 255), width=7)
        m = Image.new('L', (fw, fh), 0)
        ImageDraw.Draw(m).rounded_rectangle((0, 0, fw - 1, fh - 1), radius=10, fill=255)
        im.paste(q, (28, 28 + k * 228), m)
    return im


def lente(lado, vidro):
    """a lente: anel escuro, vidro azul-violeta com reflexos"""
    im = Image.new('RGBA', (lado, lado), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    c = lado // 2
    d.ellipse((0, 0, lado - 1, lado - 1), fill=(36, 36, 42, 255))
    d.ellipse((18, 18, lado - 19, lado - 19), fill=(78, 80, 92, 255))
    d.ellipse((34, 34, lado - 35, lado - 35), fill=(20, 22, 30, 255))
    interno = lado - 2 * 62
    g = degrade(interno, (70, 60, 170), (40, 150, 210)).convert('RGBA')
    m = Image.new('L', (interno, interno), 0)
    ImageDraw.Draw(m).ellipse((0, 0, interno - 1, interno - 1), fill=255)
    im.paste(g, (62, 62), m)
    d.ellipse((c - 34, c - 34, c + 34, c + 34), fill=(12, 12, 20, 255))
    brilho = Image.new('RGBA', im.size, (0, 0, 0, 0))
    b = ImageDraw.Draw(brilho)
    b.ellipse((c - 70, c - 92, c - 6, c - 40), fill=(255, 255, 255, 200 if vidro else 170))
    b.ellipse((c + 34, c + 30, c + 62, c + 58), fill=(255, 255, 255, 120))
    brilho = brilho.filter(ImageFilter.GaussianBlur(6))
    return Image.alpha_composite(im, brilho)


def montar(tahoe):
    margem = 100
    mask = squircle(L, margem)
    if tahoe:
        fundo = degrade(L, (252, 252, 253), (226, 228, 234))
    else:
        fundo = degrade(L, (236, 64, 86), (150, 18, 48))
    base = Image.new('RGBA', (L, L), (0, 0, 0, 0))
    base.paste(fundo, (0, 0), mask)
    if not tahoe:
        # o brilho suave no alto do fundo
        luz = Image.new('L', (L, L), 0)
        ImageDraw.Draw(luz).ellipse((150, 40, L - 150, 520), fill=60)
        luz = luz.filter(ImageFilter.GaussianBlur(80))
        branco = Image.new('RGBA', (L, L), (255, 255, 255, 0))
        branco.putalpha(Image.fromarray(np.minimum(np.array(luz), np.array(mask))))
        base = Image.alpha_composite(base, branco)
    # a tira inclinada, com sombra
    t = tira()
    t = t.resize((int(t.width * 0.78), int(t.height * 0.78)), Image.LANCZOS).rotate(-12, resample=Image.BICUBIC, expand=True)
    pos = (int(L * 0.27), int(L * 0.17))
    sombra = Image.new('RGBA', (L, L), (0, 0, 0, 0))
    a = t.getchannel('A').point(lambda v: v * (0.42 if not tahoe else 0.25))
    sombra.paste((40, 0, 10, 255) if not tahoe else (60, 60, 80, 255), (pos[0] + 14, pos[1] + 22), a)
    sombra = sombra.filter(ImageFilter.GaussianBlur(18))
    camada = Image.new('RGBA', (L, L), (0, 0, 0, 0))
    camada.paste(t, pos, t)
    obj = Image.alpha_composite(sombra, camada)
    # a lente por cima, embaixo à direita
    ln = lente(330, tahoe)
    lp = (int(L * 0.52), int(L * 0.52))
    s2 = Image.new('RGBA', (L, L), (0, 0, 0, 0))
    s2.paste((20, 0, 10, 255), (lp[0] + 10, lp[1] + 22), ln.getchannel('A').point(lambda v: v * 0.45))
    s2 = s2.filter(ImageFilter.GaussianBlur(16))
    obj = Image.alpha_composite(obj, s2)
    c2 = Image.new('RGBA', (L, L), (0, 0, 0, 0))
    c2.paste(ln, lp, ln)
    obj = Image.alpha_composite(obj, c2)
    # tudo dentro do squircle
    obj.putalpha(Image.fromarray(np.minimum(np.array(obj.getchannel('A')), np.array(mask))))
    icone = Image.alpha_composite(base, obj)
    if tahoe:
        # o fio claro de vidro na borda
        borda = squircle(L, margem + 4)
        anel = Image.fromarray(np.clip(np.array(mask, np.int16) - np.array(borda, np.int16), 0, 255).astype(np.uint8))
        luz = Image.new('RGBA', (L, L), (255, 255, 255, 0))
        luz.putalpha(anel)
        icone = Image.alpha_composite(icone, luz)
    # a sombra do ícone embaixo (como o pacote)
    sm = Image.new('RGBA', (L, L), (0, 0, 0, 0))
    sm.paste((0, 0, 0, 255), (0, 14), mask.point(lambda v: v * 0.28))
    sm = sm.filter(ImageFilter.GaussianBlur(14))
    final = Image.alpha_composite(sm, icone)
    return final.resize((512, 512), Image.LANCZOS)


for sub, tahoe in (('sequoia', False), ('tahoe', True)):
    out = os.path.join(RAIZ, sub, 'Photo Booth.png')
    montar(tahoe).save(out, optimize=True)
    print(out)
