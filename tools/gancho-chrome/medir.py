# Mede no arquivo do disco (sem o .pdb) a linha do G_GANCHOS (rust-teste/janelas/src/mj4.rs) para um chrome.dll novo:
# a função com os 16 bytes do GetBrowserLayoutParams (alinhada a 16, tem de ser única), o ponteiro para ela numa tabela
# virtual (tem de ser único) e o slot = quantos ponteiros de código vêm antes dele. Só leitura.
# Uso: python -I medir.py "C:\Program Files\Google\Chrome\Application\<versão>\chrome.dll"
import sys, struct

SIG = bytes([0x48, 0x89, 0xd0, 0x0f, 0x57, 0xc0, 0x0f, 0x11, 0x42, 0x20, 0x0f, 0x11, 0x42, 0x10, 0x0f, 0x10])

dll = sys.argv[1]
data = open(dll, 'rb').read()
pe = struct.unpack_from('<I', data, 0x3c)[0]
nsec = struct.unpack_from('<H', data, pe + 6)[0]
optsz = struct.unpack_from('<H', data, pe + 20)[0]
opt = pe + 24
ib = struct.unpack_from('<Q', data, opt + 24)[0]
secs = []
for i in range(nsec):
    o = opt + optsz + i * 40
    name = data[o:o + 8].rstrip(b'\0').decode()
    vs, va, rs, ra = struct.unpack_from('<IIII', data, o + 8)
    secs.append((name, va, vs, ra, rs))


def off2rva(off):
    for n, va, vs, ra, rs in secs:
        if ra <= off < ra + rs:
            return off - ra + va


text = [s for s in secs if s[0] == '.text'][0]
tlo, thi = text[1], text[1] + text[2]


def codigo(v):
    return tlo <= v - ib < thi


hits = []
i = data.find(SIG)
while i >= 0:
    r = off2rva(i)
    if r is not None and r % 16 == 0 and tlo <= r < thi:
        hits.append(r)
    i = data.find(SIG, i + 1)
print('funções com os 16 bytes:', [hex(h) for h in hits])
if len(hits) != 1:
    sys.exit('não é única (ou não existe): não pôr linha sem conferir à mão')
func = hits[0]
alvo = struct.pack('<Q', ib + func)
ptrs = []
j = data.find(alvo)
while j >= 0:
    if j % 8 == 0:
        ptrs.append(j)
    j = data.find(alvo, j + 1)
linhas = []
for j in ptrs:
    k = 0
    while codigo(struct.unpack_from('<Q', data, j - 8 * (k + 1))[0]):
        k += 1
    n = 0
    while codigo(struct.unpack_from('<Q', data, j + 8 * n)[0]):
        n += 1
    vt = off2rva(j) - 8 * k
    print(f'ponteiro em {hex(off2rva(j))}: slot {k}, tabela {hex(vt)} de {k + n} entradas')
    linhas.append((vt, k))
if len(linhas) != 1:
    print('AVISO: %d ponteiros (o Brave tem 2 tabelas e entra com as duas linhas; outro caso: conferir à mão)' % len(linhas))
if any(k != 123 for _, k in linhas):
    print('AVISO: slot diferente de 123 (o do Chrome desde a 157): conferir ao vivo antes de pôr na tabela')
sig = ', '.join('0x%02x' % b for b in SIG)
for vt, k in linhas:
    print(f'    GanchoChromium {{ dll: "chrome.dll", vt: {hex(vt)}, slot: {k}, func: {hex(func)}, sig: [{sig}] }},')
