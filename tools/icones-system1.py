# Gera icones\system1\*.png: os ícones em 1 bit do tema System 1 (desenho próprio do WacOS, pixel a pixel numa grade de
# 32 x 32, ampliados 4x sem suavização para 128 x 128). Só preto, branco e transparente. Rodar: python tools/icones-system1.py
import os
from PIL import Image

AQUI = os.path.dirname(os.path.abspath(__file__))
SAIDA = os.path.join(AQUI, '..', 'icones', 'system1')
P, B, T = (0, 0, 0, 255), (255, 255, 255, 255), (0, 0, 0, 0)

def tela():
    return [[T] * 32 for _ in range(32)]

def ret(g, x0, y0, x1, y1, cor):
    for y in range(y0, y1 + 1):
        for x in range(x0, x1 + 1):
            g[y][x] = cor

def caixa(g, x0, y0, x1, y1):
    # branca com contorno preto de 1 pixel
    ret(g, x0, y0, x1, y1, P)
    ret(g, x0 + 1, y0 + 1, x1 - 1, y1 - 1, B)

def linha_h(g, x0, x1, y, cor=P):
    for x in range(x0, x1 + 1):
        g[y][x] = cor

def linha_v(g, x, y0, y1, cor=P):
    for y in range(y0, y1 + 1):
        g[y][x] = cor

def pasta():
    g = tela()
    caixa(g, 3, 8, 13, 11)        # a aba
    caixa(g, 2, 10, 29, 27)       # o corpo
    linha_h(g, 3, 12, 10, B)      # a aba emenda no corpo
    linha_h(g, 13, 28, 10)
    linha_h(g, 3, 28, 12)         # a dobra da frente
    return g

def disco():
    g = tela()
    caixa(g, 2, 9, 29, 23)
    linha_h(g, 3, 28, 19)         # a faixa de baixo
    ret(g, 5, 21, 7, 21, P)       # a luz
    for x in range(18, 27, 2):    # as frestas
        linha_v(g, x, 20, 22)
    ret(g, 3, 24, 28, 24, P)      # a sombra seca
    return g

def cd():
    g = tela()
    import math
    for y in range(32):
        for x in range(32):
            d = math.hypot(x - 15.5, y - 15.5)
            if d <= 13.5:
                g[y][x] = P if d > 12.5 or (3.0 < d <= 4.0) else (T if d <= 3.0 else B)
    for y in range(8, 14):        # o brilho pontilhado
        for x in range(18, 24):
            if (x + y) % 2 == 0 and math.hypot(x - 15.5, y - 15.5) < 11:
                g[y][x] = P
    return g

def lixeira():
    g = tela()
    caixa(g, 12, 3, 19, 6)        # a alça
    caixa(g, 6, 5, 25, 9)         # a tampa
    caixa(g, 8, 9, 23, 29)        # o balde
    linha_h(g, 9, 22, 9, B)
    linha_h(g, 8, 23, 9)
    for x in (12, 16, 20):        # os frisos
        linha_v(g, x, 12, 26)
    return g

def documento():
    g = tela()
    caixa(g, 6, 2, 25, 29)
    # o canto dobrado
    for i in range(7):
        linha_h(g, 25 - 6 + i, 25, 2 + i, T)
    for i in range(7):
        g[2 + i][19 + i] = P
    linha_v(g, 19, 2, 8)
    linha_h(g, 19, 25, 8)
    for y in range(13, 26, 3):    # as linhas do texto
        linha_h(g, 9, 22, y)
    return g

def app():
    g = tela()
    # o losango clássico de aplicativo, com a mão no meio trocada por um quadrado vazado
    for y in range(32):
        for x in range(32):
            d = abs(x - 15.5) + abs(y - 15.5)
            if d <= 14.5:
                g[y][x] = P if d > 13.5 else B
    caixa(g, 11, 11, 20, 20)
    ret(g, 14, 14, 17, 17, P)
    return g

def salvar(nome, g):
    im = Image.new('RGBA', (32, 32))
    im.putdata([c for linha in g for c in linha])
    im.resize((128, 128), Image.NEAREST).save(os.path.join(SAIDA, nome + '.png'))

os.makedirs(SAIDA, exist_ok=True)
for nome, f in [('folder default', pasta), ('HD', disco), ('CD', cd), ('trash', lixeira), ('documento', documento), ('app', app)]:
    salvar(nome, f())
print('ok:', SAIDA)
