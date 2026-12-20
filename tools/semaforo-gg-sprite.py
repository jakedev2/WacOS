# Troca os botões do Golden Gate (rust-teste/comum/semaforo_mac27.inc) pelos de uma folha 96 x 96 px com os botões oficiais
# do macOS 27 (enviada pelo usuário em 07/12/2026): linha 1 fechar/minimizar/zoom (28 px em x 0, 34, 68), linha 2 os
# mesmos com o símbolo (não usada: os apps desenham o símbolo por cima), linha 3 só o inativo (x 68, y 68).
# Viram os índices 0, 1, 2 e 3 (inativo claro) do .inc: quadrados de 36 px com o botão de 28 px no meio, BGRA
# pré-multiplicado, mais a versão 18 px. O índice 4 (inativo escuro) continua o que já estava no arquivo.
# python -I tools\semaforo-gg-sprite.py <folha.png> <rust-teste\comum\semaforo_mac27.inc>
import sys, re
import numpy as np
from PIL import Image

folha, inc = sys.argv[1], sys.argv[2]
img = np.array(Image.open(folha).convert('RGBA')).astype(float)
texto = open(inc, encoding='utf-8').read()

def antigo(nome, n):
    ini = texto.index(nome + '[')
    ab = texto.index('{', ini)
    fim = texto.index('};', ab)
    nums = [int(x) for x in re.findall(r'\d+', texto[ab:fim])]
    nums = nums[2:] if len(nums) == 5 * n * n * 4 + 2 else nums  # (não há números no cabeçalho além do tamanho)
    assert len(nums) == 5 * n * n * 4, (nome, len(nums))
    return [nums[k * n * n * 4:(k + 1) * n * n * 4] for k in range(5)]

def premult_bgra(rgba):
    a = rgba[..., 3:4] / 255.0
    rgb = rgba[..., :3] * a
    out = np.concatenate([rgb[..., 2:3], rgb[..., 1:2], rgb[..., 0:1], rgba[..., 3:4]], axis=2)
    return [int(round(v)) for v in out.clip(0, 255).reshape(-1)]

def quadrado(x, y):
    q = np.zeros((36, 36, 4))
    q[4:32, 4:32] = img[y:y + 28, x:x + 28]
    return q

def reduz(q):
    # reduz em pré-multiplicado por média de área (BOX: o Lanczos deixava um halo na borda dos botões de 14 px) e volta
    a = q[..., 3:4] / 255.0
    pm = np.concatenate([q[..., :3] * a, q[..., 3:4]], axis=2)
    canais = [np.array(Image.fromarray(pm[..., c].astype(np.float32), mode='F').resize((18, 18), Image.BOX)) for c in range(4)]
    pm2 = np.stack(canais, axis=2).clip(0, 255)
    a2 = pm2[..., 3:4] / 255.0
    rgb = np.where(a2 > 0, pm2[..., :3] / np.maximum(a2, 1e-6), 0)
    return np.concatenate([rgb, pm2[..., 3:4]], axis=2)

POS = [(0, 0), (34, 0), (68, 0), (68, 68)]
velho2, velho1 = antigo('MAC27_LIGHTS', 36), antigo('MAC27_LIGHTS_1X', 18)
novo2, novo1 = [], []
for (x, y) in POS:
    q = quadrado(x, y)
    novo2.append(premult_bgra(q))
    novo1.append(premult_bgra(reduz(q)))
novo2.append(velho2[4])
novo1.append(velho1[4])

def bloco(nome, n, dados):
    linhas = [f'static const unsigned char {nome}[5][{n} * {n} * 4] = {{']
    for d in dados:
        linhas.append('    { ' + ','.join(str(v) for v in d) + ' },')
    linhas.append('};')
    return '\n'.join(linhas)

cab = ('// gerado por tools/semaforo-mac27.py e tools/semaforo-gg-sprite.py: os botões do macOS 27, 36 x 36 px BGRA\n'
       '// pré-multiplicado. 0-3 da folha oficial do Golden Gate (07/12/2026), 4 (inativo escuro) da captura 2x do Finder\n')
open(inc, 'w', encoding='utf-8', newline='\r\n').write(cab + bloco('MAC27_LIGHTS', 36, novo2) + '\n' + bloco('MAC27_LIGHTS_1X', 18, novo1) + '\n')
print('ok')
