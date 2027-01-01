//! O vidro do rust-glass (https://github.com/MasterKPG/rust-glass, MIT/Apache-2.0) desenhado pela placa de vídeo, com
//! a mesma ótica: `gpu/glass.wgsl` (lente, dispersão, borda, luz, sombra colorida, luz do toque e a fusão das formas
//! por mínimo suave), `gpu/common.wgsl` (superelipse e antisserrilhado), `gpu/blur.wgsl` (a cadeia de mipmaps com
//! filtro tenda) e `gpu/stats.wgsl` (luminância e contraste atrás do vidro), traduzidos de WGSL para HLSL.
//!
//! Como no rust-glass, o vidro dobra e desfoca o que já foi desenhado: `desenhar` descarrega o D2D, copia a área atrás
//! do vidro do alvo do `ID2D1DeviceContext` (a swap chain da janela), monta os mipmaps, sombreia o vidro numa
//! textura e a desenha de volta no mesmo contexto. Com `Fundo::Desenhar` quem chama desenha o fundo numa camada
//! própria (a Central de Controle, cujo vidro de verdade está noutra janela).
//!
//! Só funciona num contexto ligado a uma textura do Direct3D 11 (as janelas da Composição); num HwndRenderTarget, ou
//! se o shader falhar, devolve `false` e quem chamou desenha do jeito de antes. Sem alocação por quadro: as texturas
//! crescem em degraus de 64 px e ficam guardadas por dispositivo.
use std::cell::RefCell;

use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

use crate::liquido::{instancia, Inst, Vidro, V2};
use crate::RectF;

/// níveis da cadeia de desfoque (MIPS)
const MIPS: u32 = 6;
/// HALF_BLUR / HALF_MIN: o miolo do vidro grande e desfocado sai em meia resolução
const HALF_BLUR: f32 = 6.0;
const HALF_MIN: f32 = 64.0;

pub const HLSL: &str = r#"
Texture2D T0 : register(t0);
Texture2D T1 : register(t1);
SamplerState S0 : register(s0);
cbuffer C : register(b0) {
    float4 bounds; float4 clipr; float4 tintp; float4 conta;
    float4 lente; float4 disp; float4 face; float4 aro;
    float4 luz; float4 pinch; float4 sombra; float4 brilho;
    float4 interior;
    float4 maca; float4 cara; float4 brio;
    float4 F[18];
    float4 G0; // tamanho válido do fundo (px), tamanho da textura do nível 0
    float4 G1; // luz.xy, pixels por ponto, qualidade
    float4 G2; // origem da saída (px do fundo), escala da saída (1 ou 2), 0
    float4 G3; // passadas auxiliares: retângulo / tamanhos
};
struct V { float4 pos : SV_Position; };
V vs(uint id : SV_VertexID) {
    V o;
    float2 uv = float2((id << 1) & 2, id & 2);
    o.pos = float4(uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return o;
}

// ---- common.wgsl
float3 sd_squircle(float2 p, float2 half_, float2 r_in, float n) {
    float2 r = max(min(r_in, half_), 0.001);
    float2 s = float2(p.x >= 0 ? 1 : -1, p.y >= 0 ? 1 : -1);
    float2 q = abs(p) - (half_ - r);
    float3 res;
    if (q.x > 0.0 && q.y > 0.0) {
        float2 u = q / r;
        float l = pow(pow(u.x, n) + pow(u.y, n), 1.0 / n);
        float k = pow(max(l, 1e-6), 1.0 - n);
        float2 g = float2(pow(u.x, n - 1.0), pow(u.y, n - 1.0)) * k / r;
        float gl = max(length(g), 1e-5);
        res = float3((l - 1.0) / gl, s * g / gl);
    } else {
        float2 e = q - r;
        res = e.x > e.y ? float3(e.x, s.x, 0.0) : float3(e.y, 0.0, s.y);
    }
    return res;
}
float edge_aa(float d) { return smoothstep(0.72, -0.72, d); }
float clip_coverage(float4 c, float2 p) { return (p.x < c.x || p.y < c.y || p.x > c.z || p.y > c.w) ? 0.0 : 1.0; }
float luma(float3 c) { return dot(c, float3(0.299, 0.587, 0.114)); }

// ---- glass.wgsl
struct Field { float d; float2 n; float4 tint; float half_; };
Field field(float k, float2 p) {
    float3 f0 = sd_squircle(p - F[0].xy, F[0].zw, F[1].xy, F[1].z);
    Field f;
    f.d = f0.x; f.n = f0.yz; f.tint = F[2]; f.half_ = min(F[0].z, F[0].w);
    int count = (int)conta.x;
    [loop] for (int i = 1; i < count; i++) {
        float4 a = F[i * 3], b4 = F[i * 3 + 1], t4 = F[i * 3 + 2];
        float3 b = sd_squircle(p - a.xy, a.zw, b4.xy, b4.z);
        float kk = max(k, 0.001);
        float t = clamp(0.5 + 0.5 * (b.x - f.d) / kk, 0.0, 1.0);
        f.n = lerp(b.yz, f.n, t);
        f.tint = lerp(t4, f.tint, t);
        f.half_ = lerp(min(a.z, a.w), f.half_, t);
        f.d = lerp(b.x, f.d, t) - kk * t * (1.0 - t);
    }
    f.n = f.n / max(length(f.n), 1e-4);
    return f;
}
float field_d(float k, float2 p) {
    float d = sd_squircle(p - F[0].xy, F[0].zw, F[1].xy, F[1].z).x;
    int count = (int)conta.x;
    [loop] for (int i = 1; i < count; i++) {
        float4 a = F[i * 3], b4 = F[i * 3 + 1];
        float b = sd_squircle(p - a.xy, a.zw, b4.xy, b4.z).x;
        float kk = max(k, 0.001);
        float t = clamp(0.5 + 0.5 * (b - d) / kk, 0.0, 1.0);
        d = lerp(b, d, t) - kk * t * (1.0 - t);
    }
    return d;
}
float bevel(float t) { float u = 1.0 - saturate(t); return 1.0 - sqrt(max(1.0 - u * u, 0.0)); }
float lensf(float depth, float side, float w) {
    float wide = clamp(1.0 + 1.5 * w, 0.4, 3.0);
    float d = lente.z * bevel(depth / max(lente.w, 0.5)) - lente.x * lerp(1.0, side, tintp.x) * bevel(depth / max(lente.y * wide, 0.5));
    if (pinch.x > 0.0) {
        float h = sin(3.14159265 * saturate(depth / max(pinch.y, 1.0)));
        d += pinch.x * (1.0 + 0.3 * w) * lerp(1.0, 1.0 - side, tintp.x) * h * h;
    }
    return d;
}
float gauss(float x) { return exp(-x * x); }
float3 bicubic(float2 uv, float lod) {
    uint w, h, nl;
    T0.GetDimensions((uint)lod, w, h, nl);
    float2 dim = float2(w, h);
    float2 x = uv * dim - 0.5;
    float2 f = frac(x);
    float2 i = floor(x);
    float2 w0 = (1.0 - f) * (1.0 - f) * (1.0 - f) / 6.0;
    float2 w1 = (4.0 - 6.0 * f * f + 3.0 * f * f * f) / 6.0;
    float2 w3 = f * f * f / 6.0;
    float2 w2 = 1.0 - w0 - w1 - w3;
    float2 g0 = w0 + w1;
    float2 g1 = w2 + w3;
    float2 h0 = (i - 0.5 + w1 / g0) / dim;
    float2 h1 = (i + 1.5 + w3 / g1) / dim;
    float3 a = T0.SampleLevel(S0, float2(h0.x, h0.y), lod).rgb;
    float3 b = T0.SampleLevel(S0, float2(h1.x, h0.y), lod).rgb;
    float3 c = T0.SampleLevel(S0, float2(h0.x, h1.y), lod).rgb;
    float3 d = T0.SampleLevel(S0, float2(h1.x, h1.y), lod).rgb;
    return lerp(lerp(d, c, g0.x), lerp(b, a, g0.x), g0.y);
}
float3 sample_bg(float2 p, float r) {
    float2 q = clamp(p, 0.5, G0.xy - 0.5);
    float2 uv = q / G0.zw;
    float3 res;
    if (r < 0.35) {
        res = T0.SampleLevel(S0, uv, 0.0).rgb;
    } else {
        float lod = clamp(log2(1.0 + r * 0.75), 0.0, 5.0);
        if (G1.w > 1.5) {
            res = T0.SampleLevel(S0, uv, lod).rgb;
        } else {
            float l0 = floor(lod);
            float3 a = bicubic(uv, l0);
            if (lod - l0 < 0.02) {
                res = a;
            } else {
                float3 first = a;
                if (l0 < 0.5) first = T0.SampleLevel(S0, uv, 0.0).rgb;
                res = lerp(first, bicubic(uv, min(l0 + 1.0, 5.0)), lod - l0);
            }
        }
    }
    return res;
}
float3 sample_wide(float2 p, float r) {
    float2 q = clamp(p, 0.5, G0.xy - 0.5);
    float lod = clamp(round(log2(1.0 + r * 0.75)), 0.0, 5.0);
    float3 res;
    if (G1.w > 1.5) res = T0.SampleLevel(S0, q / G0.zw, lod).rgb;
    else res = bicubic(q / G0.zw, lod);
    return res;
}
float4 bicubic4(float2 uv, float lod) {
    uint w, h, nl;
    T0.GetDimensions((uint)lod, w, h, nl);
    float2 dim = float2(w, h);
    float2 x = uv * dim - 0.5;
    float2 f = frac(x);
    float2 i = floor(x);
    float2 w0 = (1.0 - f) * (1.0 - f) * (1.0 - f) / 6.0;
    float2 w1 = (4.0 - 6.0 * f * f + 3.0 * f * f * f) / 6.0;
    float2 w3 = f * f * f / 6.0;
    float2 w2 = 1.0 - w0 - w1 - w3;
    float2 g0 = w0 + w1;
    float2 g1 = w2 + w3;
    float2 h0 = (i - 0.5 + w1 / g0) / dim;
    float2 h1 = (i + 1.5 + w3 / g1) / dim;
    float4 a = T0.SampleLevel(S0, float2(h0.x, h0.y), lod);
    float4 b = T0.SampleLevel(S0, float2(h1.x, h0.y), lod);
    float4 c = T0.SampleLevel(S0, float2(h0.x, h1.y), lod);
    float4 d = T0.SampleLevel(S0, float2(h1.x, h1.y), lod);
    return lerp(lerp(d, c, g0.x), lerp(b, a, g0.x), g0.y);
}
// sample_bg com o alfa: a camada transparente (o conteúdo de um menu) desfocada sem virar preto
float4 sample_bg4(float2 p, float r) {
    float2 q = clamp(p, 0.5, G0.xy - 0.5);
    float2 uv = q / G0.zw;
    float4 res;
    if (r < 0.35) {
        res = T0.SampleLevel(S0, uv, 0.0);
    } else {
        float lod = clamp(log2(1.0 + r * 0.75), 0.0, 5.0);
        float l0 = floor(lod);
        float4 a = bicubic4(uv, l0);
        float4 first = a;
        if (l0 < 0.5) first = T0.SampleLevel(S0, uv, 0.0);
        res = (lod - l0 < 0.02) ? a : lerp(first, bicubic4(uv, min(l0 + 1.0, 5.0)), lod - l0);
    }
    return res;
}
float3 vibrance(float3 c, float s) { return max(lerp(luma(c).xxx, c, s), 0.0); }

float4 shade(float2 p) {
    float ppp = G1.z;
    Field f = field(conta.w, p);
    float d = f.d;
    float2 n = f.n;
    float cov = edge_aa(d);
    float opacity = disp.w;
    float4 under = 0;
    if (cov < 1.0 && sombra.x > 0.001) {
        float ds = field_d(conta.w, p - float2(0.0, sombra.z));
        float soft = 1.0 / (1.0 + exp(ds / (sombra.y * 0.38)));
        float contact = exp(-max(d, 0.0) / (1.2 * ppp)) * min(aro.z, 0.3) * 0.30;
        float a = clamp(sombra.x * soft + contact * opacity, 0.0, 1.0);
        float3 rgb = 0;
        if (sombra.w > 0.0 && a > 0.004 && G1.w < 1.5) {
            float2 q = p - n * (max(d, 0.0) + f.half_ * 0.95);
            float spread_px = max(f.half_ * 1.6, 10.0 * ppp);
            float3 bg = vibrance(sample_wide(lerp(q, pinch.zw, 0.55), spread_px), 2.4);
            rgb = min(bg * bg * 1.05, 1.0) * sombra.w;
        }
        under = float4(rgb * a, a);
    }
    float4 outc = under;
    [branch] if (cov > 0.0) {
        float depth = max(-d, 0.0);
        float op = opacity;
        float cb = cos(face.w), sb = sin(face.w);
        float2 light = float2(G1.x * cb - G1.y * sb, G1.x * sb + G1.y * cb);
        float facing = dot(n, light);
        float nearv = max(facing, 0.0);
        float farv = max(-facing, 0.0);
        float even = lerp(1.0, -0.55, smoothstep(0.0, 0.5, farv));
        float dispersion = disp.x * even * (1.0 - tintp.y);
        float corner = disp.x * 2.0 * n.x * n.y * tintp.y;
        float2 base = pinch.zw + (p - pinch.zw) / max(disp.z, 0.05);
        float side = n.x * n.x * n.x * n.x;
        float shift = lensf(depth, side, 0.0);
        float foot = abs(1.0 - lensf(depth + 0.5, side, 0.0) + lensf(max(depth - 0.5, 0.0), side, 0.0));
        float blur = disp.y * lerp(0.45, 1.0, smoothstep(0.0, max(lente.y, 1.0), depth));
        float3 c;
        float spread = abs(shift * dispersion) + abs(corner) * 4.0 * step(depth, max(pinch.y, lente.y));
        [branch] if (blur < 3.0 && (spread > 0.35 || foot > 1.3) && G1.w < 1.5) {
            float3 sum = 0, wsum = 0;
            float rr = max(blur < 1.2 ? 0.0 : blur, min(foot * 0.09, 2.0));
            int steps = abs(corner) > 0.1 ? 16 : 8;
            [loop] for (int i = 0; i < steps; i++) {
                float t = (i + 0.5) / steps;
                float sub = ((float)(((uint)i * 5u + 2u) % (uint)steps) + 0.5) / steps - 0.5;
                float3 w = max(1.0 - abs(t.xxx - float3(0.0, 0.5, 1.0)) * 1.9, 0.0);
                float hue = 1.0 - 2.0 * t;
                float k = lensf(max(depth + sub, 0.0), side, corner * hue) * (1.0 + dispersion * hue) - sub;
                sum += sample_bg(base + n * k, rr) * w;
                wsum += w;
            }
            c = sum / wsum;
        } else {
            blur = max(blur, min((foot - 1.0) * 0.4, 6.0));
            if (spread > 0.35 && G1.w < 1.5) {
                c.r = sample_bg(base + n * shift * (1.0 + dispersion), blur).r;
                c.g = sample_bg(base + n * shift, blur).g;
                c.b = sample_bg(base + n * shift * (1.0 - dispersion), blur).b;
            } else {
                c = sample_bg(base + n * shift, blur);
            }
        }
        if (aro.w > 0.0 && G1.w < 1.5) {
            float e = aro.w * (1.0 - 0.5 * tintp.z) * exp(-depth / max(lente.y * 0.8, 1.0));
            if (e > 0.008) {
                float2 q = p + n * (lente.y * 0.8 + 6.0 * ppp);
                c = lerp(c, vibrance(sample_wide(q, 14.0 * ppp), 1.5), e);
            }
        }
        c = vibrance(c, lerp(1.0, face.z, op));
        float lum = luma(c);
        float lo = lerp(0.0, face.x, op);
        float hi = lerp(1.0, face.y, op);
        c = lo.xxx + c * (hi - lo);
        float ta = f.tint.a * op;
        if (ta > 0.0) {
            float3 toned = f.tint.rgb * (0.86 + 0.26 * lum) + (0.05 * lum).xxx;
            c = lerp(c, lerp(f.tint.rgb, toned, tintp.w), ta);
        }
        float body = max(min(f.half_ * 0.95, 34.0 * ppp), 1.0);
        float e = 1.0 - smoothstep(0.0, body, depth);
        c = c * (1.0 - luz.y * e * e * nearv * op);
        c = lerp(c, 1.0.xxx, luz.x * e * e * farv * op);
        float sd = -d;
        float edge = gauss(max(sd - 0.18 * ppp, 0.0) / max(0.40 * ppp, 0.7));
        if (edge > 0.01 && aro.z > 0.0) {
            float2 q = lerp(p - n * f.half_, pinch.zw, 0.8);
            float3 body_c = vibrance(sample_wide(q, max(f.half_ * 0.85, 6.0 * ppp)), 10.0);
            float k = aro.z * edge * op * (1.0 - 0.92 * smoothstep(0.1, 0.8, farv));
            c = lerp(c, body_c * 0.5, k);
        }
        float band_w = max(min(lente.y * 0.55, f.half_ * 0.5), 2.0 * ppp);
        float band = 1.0 - smoothstep(0.0, band_w, depth);
        float3 toward = lerp(0.0.xxx, 1.0.xxx, tintp.z);
        c = lerp(c, toward, band * band * lerp(0.05, 0.0, tintp.z) * op);
        float rw = max(aro.y, 0.9);
        float line_ = gauss((sd - rw * 0.55) / (rw * 0.68));
        float softv = exp(-max(sd, 0.0) / (rw * 3.2));
        float profile = 0.55 * line_ + 0.45 * softv * (1.0 - 0.5 * tintp.z);
        float halo = exp(-depth / max(2.0 * ppp, 0.8)) * min(luz.x * 2.4, 0.6) * smoothstep(0.0, 0.5, farv);
        float dir = (1.0 - 0.9 * aro.z) * pow(nearv, 1.6) + pow(farv, 1.2);
        float key = luz.w + (1.0 - luz.w) * min(dir, 1.0);
        float3 rim_rgb = lerp(1.0.xxx, min(vibrance(c, 1.4) * 1.5 + 0.15, 1.0), 0.25);
        float rim_a = clamp(aro.x * (key * profile + dir * halo), 0.0, 1.0) * op;
        c = lerp(c, rim_rgb, rim_a);
        c = lerp(c, 1.0.xxx, luz.z * op);
        if (brilho.z > 0.001) {
            float2 q = (p - brilho.xy) / max(brilho.w, 1.0);
            float w = brilho.z * exp(-dot(q, q) * 1.6);
            c = lerp(c, 1.0.xxx, clamp(w * lerp(0.42, 0.30, tintp.z) + w * profile * 0.6, 0.0, 1.0) * op);
        }
        float fade = smoothstep(0.0, 0.25, op);
        float a = cov * fade;
        outc = float4(clamp(c, 0.0, 1.0) * a, a) + under * (1.0 - a);
    }
    return outc;
}
// ---- "Apple Liquid Glass" (experimental, liquido::apple): written for WacOS from published measurements of Apple's
// glass (see liquido.rs, `receita`). maca = on, lens, lift, chroma gain; cara = emission, transmittance, border,
// border directionality; brio = glint, inner shadow, clear (0..1), scale of the 20 pt bevel
float lum709(float3 c) { return dot(c, float3(0.2126, 0.7152, 0.0722)); }
// outside the captured background: mirrored, not a stretched edge pixel
float2 espelha(float2 p) { float2 s = G0.xy; p = abs(p); return clamp(s - abs(s - p), 0.5, s - 0.5); }
float desvio(float depth) { return lente.x * bevel(depth / max(lente.y, 0.5)); }
float4 shade_maca(float2 p) {
    float ppp = G1.z, op = disp.w;
    Field f = field(conta.w, p);
    float d = f.d;
    // one physical pixel of coverage: a wider edge would wash the first row of the glint away
    float cov = saturate(0.5 - d);
    float cb = cos(face.w), sb = sin(face.w);
    float2 light = float2(G1.x * cb - G1.y * sb, G1.x * sb + G1.y * cb);
    float2 n = f.n;
    float perp = abs(n.x * light.y - n.y * light.x); // 0 on the walls that face the light, 1 on the others
    float4 under = 0;
    if (cov < 1.0) {
        float a = 0;
        if (sombra.x > 0.001) {
            float ds = field_d(conta.w, p - float2(0.0, sombra.z));
            a = sombra.x / (1.0 + exp(ds / (sombra.y * 0.38)));
        }
        float borda = cara.z * op * lerp(1.0, perp, cara.w) * saturate(1.0 - max(d, 0.0) / max(0.75 * ppp, 1.0));
        under = float4(0, 0, 0, 1.0 - (1.0 - a) * (1.0 - borda));
    }
    float4 outc = under;
    [branch] if (cov > 0.0) {
        float depth = max(-d, 0.0);
        // the bending follows a rounder outline than the shape: with a corner tighter than the bevel, the direction
        // would jump along the diagonal
        float2 nr = n;
        if (conta.x < 1.5) {
            float2 r = max(F[1].xy, min(lente.y * 1.25, min(F[0].z, F[0].w)));
            nr = sd_squircle(p - F[0].xy, F[0].zw, r, F[1].z).yz;
            nr = normalize(lerp(n, nr, saturate(depth / (2.0 * ppp))) + 1e-5);
        }
        float2 base = pinch.zw + (p - pinch.zw) / max(disp.z, 0.05);
        float off = desvio(depth);
        float foot = abs(1.0 + desvio(max(depth - 0.5, 0.0)) - desvio(depth + 0.5));
        float blur = disp.y;
        float3 c = 0;
        [branch] if (foot > 1.3 && blur < 3.0 && G1.w < 1.5) {
            // near the edge one pixel covers many of the background
            [loop] for (int i = 0; i < 8; i++) {
                float sub = (i + 0.5) / 8.0 - 0.5;
                c += sample_bg(espelha(base - nr * (sub + desvio(max(depth + sub, 0.0)))), max(blur, min(foot * 0.09, 2.0)));
            }
            c /= 8.0;
        } else {
            c = sample_bg(espelha(base - nr * off), max(blur, min((foot - 1.0) * 0.4, 6.0)));
        }
        // the face: luminance and colour go through the glass separately
        float Y = lum709(c);
        float3 cf = cara.x + cara.y * (Y + maca.z * Y * (1.0 - Y)) + maca.w * (c - Y);
        // the far wall of the bevel, a faint shade from above
        float s = saturate(1.0 + field_d(conta.w, p - float2(0.0, 6.0 * ppp) * (1.0 - 0.5 * perp)) / (16.0 * ppp));
        cf *= 1.0 - brio.y * s * s;
        float ta = f.tint.a;
        if (ta > 0.0) {
            float3 t = max(f.tint.rgb, 0.0);
            float yl = saturate(Y);
            float3 claro = (0.7606 + 0.2394 * pow(yl, 0.9067)) * pow(t, 1.0 + 0.0704 * (1.0 - yl));
            float3 esc = lerp(0.0861 * min(1.0, yl / 0.6202), 1.0 - 0.0156 * pow(min(1.0, yl / 0.4684), 1.8564), t);
            float3 tom = maca.y > 0.5 ? t : lerp(claro, esc, tintp.z);
            cf = lerp(cf, tom, ta);
        }
        cf = lerp(cf, 1.0.xxx, luz.z);
        // the press light: under the pointer, spreading through the glass
        if (brilho.z > 0.001) {
            float2 q = (p - brilho.xy) / max(brilho.w, 1.0);
            cf = lerp(cf, 1.0.xxx, saturate(brilho.z * exp(-dot(q, q) * 1.6) * lerp(0.34, 0.22, tintp.z)));
        }
        // the glint recolours the face instead of adding white: over colour, it shines in that colour
        float W = max(1.2 * ppp, 1.0);
        float m = saturate(brio.x * (1.0 - perp) * (saturate(1.0 - depth / W) + 0.21 * saturate(1.0 - depth / (4.0 * W))));
        cf = max(cf, 0.0);
        float yf = lum709(cf);
        float3 alvo = lerp(1.6 + 2.85 * (cf - yf), 2.34 + 3.58 * yf + 0.78 * (cf - yf), brio.z);
        cf = lerp(cf, alvo, m);
        cf = lerp(c, cf, op);
        float a = cov * smoothstep(0.0, 0.25, op);
        outc = float4(saturate(cf) * a, a) + under * (1.0 - a);
    }
    return outc;
}
// o vidro: saída em G2.z (1 = pixel cheio, 2 = meia resolução do miolo)
float4 ps_vidro(V i) : SV_Target {
    float2 p = G2.xy + i.pos.xy * G2.z;
    if (conta.y > 0.5) {
        // forming_blur numa camada transparente: o desfocado no lugar do nítido, pela cobertura e pela presença
        float cv = edge_aa(field_d(conta.w, p));
        float a = cv * smoothstep(0.0, 0.25, disp.w);
        float4 o = T0.SampleLevel(S0, clamp(p, 0.5, G0.xy - 0.5) / G0.zw, 0.0);
        // conta.z: a opacidade da revelação do conteúdo, só dentro da forma
        return lerp(o, sample_bg4(p, disp.y), a) * (1.0 - conta.z * cv) * clip_coverage(clipr, p);
    }
    if (G2.z < 1.5 && interior.z > interior.x && p.x > interior.x && p.y > interior.y && p.x < interior.z && p.y < interior.w) {
        // o miolo desenhado em meia resolução, ampliado (o filtro bilinear do rust-glass)
        return T1.SampleLevel(S0, (p - interior.xy + 2.0) / (2.0 * G3.xy), 0) * clip_coverage(clipr, p);
    }
    if (maca.x > 0.5) return shade_maca(p) * clip_coverage(clipr, p);
    return shade(p) * clip_coverage(clipr, p);
}
// ---- passadas da cadeia de desfoque
// G2.xy..G3.xy = a parte válida da cópia, G3.zw = 1/tamanho da textura da cópia
float4 ps_copia(V i) : SV_Target {
    float2 q = clamp(i.pos.xy, G2.xy + 0.5, G3.xy - 0.5);
    // G1.rgb: a cor de baixo onde o fundo é transparente (pré-multiplicado por cima dela)
    float4 c = T0.SampleLevel(S0, q * G3.zw, 0);
    if (G2.w > 0.5) return c; // camada: mantém o alfa
    return float4(c.rgb + G1.rgb * (1.0 - c.a), 1);
}
// blur.wgsl fs: o filtro tenda (G3.xy = 1/tamanho do destino)
float4 ps_tenda(V i) : SV_Target {
    uint w, h, nl;
    T0.GetDimensions(0, w, h, nl);
    float2 px = 1.0 / float2(w, h);
    float2 uv = i.pos.xy * G3.xy;
    float4 c = T0.SampleLevel(S0, uv, 0.0) * 4.0;
    c += T0.SampleLevel(S0, uv + px * float2(-1.0, -1.0), 0.0);
    c += T0.SampleLevel(S0, uv + px * float2(1.0, -1.0), 0.0);
    c += T0.SampleLevel(S0, uv + px * float2(-1.0, 1.0), 0.0);
    c += T0.SampleLevel(S0, uv + px * float2(1.0, 1.0), 0.0);
    return c / 8.0;
}
// stats.wgsl: luminância média e desvio atrás do vidro (G3 = retângulo em px do fundo)
float4 ps_medida(V i) : SV_Target {
    const int N = 8;
    float2 r0 = G3.xy, r1 = G3.zw;
    float2 size = max(r1 - r0, 1.0);
    float lod = clamp(log2(max(size.x, size.y) / N), 0.0, 4.0);
    float m = 0, m2 = 0;
    [loop] for (int y = 0; y < N; y++) {
        [loop] for (int x = 0; x < N; x++) {
            float2 t = (float2(x, y) + 0.5) / N;
            float2 p = clamp(lerp(r0, r1, t), 0.5, G0.xy - 0.5);
            float3 c = T0.SampleLevel(S0, p / G0.zw, lod).rgb;
            float l = dot(c, float3(0.299, 0.587, 0.114));
            m += l;
            m2 += l * l;
        }
    }
    float k = N * N;
    m /= k;
    return float4(m, sqrt(max(m2 / k - m * m, 0.0)), 0, 1);
}
"#;

type D3DCompileFn = unsafe extern "system" fn(*const core::ffi::c_void, usize, PCSTR, *const core::ffi::c_void, *mut core::ffi::c_void, PCSTR, PCSTR, u32, u32, *mut Option<ID3DBlob>, *mut Option<ID3DBlob>) -> HRESULT;

/// A cor opaca que fica por baixo do fundo copiado onde ele é transparente (o fundo da janela atrás de uma cena
/// desenhada à parte); preto = como está
pub fn base(c: [f32; 3]) {
    BASE.with(|b| b.set(c));
}

/// a última falha (para o log de quem usa)
pub fn erro() -> String {
    ESTADO.with(|e| e.borrow().erro.clone())
}

/// os shaders compilados do processo (o código não depende do dispositivo): compilados uma vez, numa thread, logo na
/// abertura (aquecer). Antes o primeiro vidro de cada thread compilava os cinco na hora (dezenas de ms: o tranco
/// da primeira abertura do Alt+Tab, da Central e dos menus)
static COMPILADOS: std::sync::Mutex<Vec<(String, std::result::Result<Vec<u8>, String>)>> = std::sync::Mutex::new(Vec::new());
const ENTRADAS: [(&str, &str); 5] = [("vs", "vs_4_0"), ("ps_vidro", "ps_4_0"), ("ps_copia", "ps_4_0"), ("ps_tenda", "ps_4_0"), ("ps_medida", "ps_4_0")];
/// compila os shaders do vidro numa thread agora (a primeira peça já os acha prontos)
pub fn aquecer() {
    static FEITO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if FEITO.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let _ = std::thread::Builder::new().name("liquido-shaders".into()).spawn(|| {
        let t0 = std::time::Instant::now();
        for (e, p) in ENTRADAS {
            let _ = compilar(e, p);
        }
        let _ = RECUSADO.with(|r| r.borrow_mut().take());
        AQUECIDO_MS.store(t0.elapsed().as_millis() as u32 + 1, std::sync::atomic::Ordering::Relaxed);
    });
}
static AQUECIDO_MS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// quanto a compilação dos shaders levou (ms), quando já acabou
pub fn aquecido_ms() -> Option<u32> {
    let v = AQUECIDO_MS.load(std::sync::atomic::Ordering::Relaxed);
    (v > 0).then(|| v - 1)
}
fn compilar(entrada: &str, perfil: &str) -> Result<Vec<u8>> {
    let chave = format!("{entrada}/{perfil}");
    let mut cache = COMPILADOS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, r)) = cache.iter().find(|(k, _)| *k == chave) {
        return match r {
            Ok(b) => Ok(b.clone()),
            Err(m) => {
                RECUSADO.with(|r| *r.borrow_mut() = Some(m.clone()));
                Err(E_FAIL.into())
            }
        };
    }
    let r = compilar_cru(entrada, perfil);
    match &r {
        Ok(b) => cache.push((chave, Ok(b.clone()))),
        Err(_) => {
            if let Some(m) = RECUSADO.with(|r| r.borrow().clone()) {
                cache.push((chave, Err(m))); // recusado pelo compilador: não muda nesta sessão
            }
        }
    }
    r
}
fn compilar_cru(entrada: &str, perfil: &str) -> Result<Vec<u8>> {
    static FN: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    let f = FN.get_or_init(|| unsafe {
        let m = LoadLibraryW(w!("d3dcompiler_47.dll")).ok()?;
        GetProcAddress(m, s!("D3DCompile")).map(|p| p as usize)
    });
    let Some(f) = *f else {
        RECUSADO.with(|r| *r.borrow_mut() = Some("d3dcompiler_47.dll indisponível".into()));
        return Err(E_FAIL.into());
    };
    let comp: D3DCompileFn = unsafe { std::mem::transmute(f) };
    let e = std::ffi::CString::new(entrada).unwrap();
    let p = std::ffi::CString::new(perfil).unwrap();
    let (mut code, mut err): (Option<ID3DBlob>, Option<ID3DBlob>) = (None, None);
    let hr = unsafe { comp(HLSL.as_ptr() as *const _, HLSL.len(), s!("liquido.hlsl"), std::ptr::null(), std::ptr::null_mut(), PCSTR(e.as_ptr() as *const u8), PCSTR(p.as_ptr() as *const u8), 1 << 15, 0, &mut code, &mut err) };
    if hr.is_err() {
        let msg = err.map(|er| unsafe { String::from_utf8_lossy(std::slice::from_raw_parts(er.GetBufferPointer() as *const u8, er.GetBufferSize())).into_owned() }).unwrap_or_default();
        // (sem mexer no ESTADO: quem compila está dentro dele) o shader recusado não muda: desiste nesta sessão
        RECUSADO.with(|r| *r.borrow_mut() = Some(format!("{entrada}: {}", msg.trim())));
        return Err(hr.into());
    }
    let code = code.ok_or(Error::from(E_FAIL))?;
    Ok(unsafe { std::slice::from_raw_parts(code.GetBufferPointer() as *const u8, code.GetBufferSize()) }.to_vec())
}

/// uma textura de trabalho (que só cresce) com as vistas por nível
struct Tex {
    tex: ID3D11Texture2D,
    w: u32,
    h: u32,
    /// vista de todos os níveis
    srv: ID3D11ShaderResourceView,
    /// por nível: (vista de leitura só daquele nível, alvo)
    niveis: Vec<(ID3D11ShaderResourceView, Option<ID3D11RenderTargetView>)>,
    /// o bitmap do D2D por cima (só a saída), com o dispositivo do D2D a que pertence
    bmp: Option<(ID2D1Device, ID2D1Bitmap1)>,
}
#[derive(Default)]
struct Gpu {
    dev: Option<ID3D11Device>,
    vs: Option<ID3D11VertexShader>,
    ps_vidro: Option<ID3D11PixelShader>,
    ps_copia: Option<ID3D11PixelShader>,
    ps_tenda: Option<ID3D11PixelShader>,
    ps_medida: Option<ID3D11PixelShader>,
    samp: Option<ID3D11SamplerState>,
    cb: Option<ID3D11Buffer>,
    /// o rasterizador das passadas: sem corte de faces e sem recorte (o do contexto pode ser de outro)
    rs: Option<ID3D11RasterizerState>,
    /// 0: a cópia do alvo; 1: a cadeia com os mipmaps; 2: a saída; 3: o miolo em meia resolução; 4: o fundo desenhado
    tex: [Option<Tex>; 5],
    /// o segundo contexto do D2D para desenhar o fundo (Fundo::Desenhar)
    dc2: Option<(ID2D1Device, ID2D1DeviceContext)>,
    /// as medidas (1 x 1, R32G32) e as cópias para ler na CPU, em anel
    medida: Option<(ID3D11Texture2D, ID3D11RenderTargetView)>,
    leitura: Vec<(ID3D11Texture2D, u64, bool)>,
    prox_leitura: usize,
    falhou: bool,
}
#[derive(Default)]
struct Estado {
    gpu: Gpu,
    erro: String,
    /// as últimas medidas por chave: (chave, média, desvio)
    medidas: Vec<(u64, f32, f32)>,
}
thread_local! {
    /// o shader foi recusado pelo compilador (a mensagem)
    static RECUSADO: RefCell<Option<String>> = const { RefCell::new(None) };
    /// a cor de baixo do fundo copiado (onde ele é transparente)
    static BASE: std::cell::Cell<[f32; 3]> = const { std::cell::Cell::new([0.0; 3]) };
    static ESTADO: RefCell<Estado> = RefCell::new(Estado::default());
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Consts {
    inst: Inst,
    g0: [f32; 4],
    g1: [f32; 4],
    g2: [f32; 4],
    g3: [f32; 4],
}

unsafe fn preparar(g: &mut Gpu, d3d: &ID3D11Device) -> Result<()> {
    if g.dev.as_ref() == Some(d3d) && g.ps_vidro.is_some() {
        return Ok(());
    }
    *g = Gpu::default();
    let mut vs = None;
    d3d.CreateVertexShader(&compilar("vs", "vs_4_0")?, None, Some(&mut vs))?;
    let ps = |e: &str| -> Result<Option<ID3D11PixelShader>> {
        let mut p = None;
        d3d.CreatePixelShader(&compilar(e, "ps_4_0")?, None, Some(&mut p))?;
        Ok(p)
    };
    g.ps_vidro = ps("ps_vidro")?;
    g.ps_copia = ps("ps_copia")?;
    g.ps_tenda = ps("ps_tenda")?;
    g.ps_medida = ps("ps_medida")?;
    g.vs = vs;
    let sd = D3D11_SAMPLER_DESC {
        Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
        AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
        ComparisonFunc: D3D11_COMPARISON_NEVER,
        MaxLOD: f32::MAX,
        ..Default::default()
    };
    d3d.CreateSamplerState(&sd, Some(&mut g.samp))?;
    let rd = D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: TRUE, ..Default::default() };
    d3d.CreateRasterizerState(&rd, Some(&mut g.rs))?;
    let bd = D3D11_BUFFER_DESC { ByteWidth: std::mem::size_of::<Consts>().div_ceil(16) as u32 * 16, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() };
    d3d.CreateBuffer(&bd, None, Some(&mut g.cb))?;
    g.dev = Some(d3d.clone());
    Ok(())
}

/// a textura `i` com pelo menos w x h (cresce em degraus de 64 px: com 64 os 6 níveis dividem exato)
unsafe fn tex(g: &mut Gpu, d3d: &ID3D11Device, i: usize, w: u32, h: u32, fmt: DXGI_FORMAT, mips: u32, alvo: bool, copia: bool) -> Result<()> {
    if matches!(&g.tex[i], Some(t) if t.w >= w && t.h >= h) {
        return Ok(());
    }
    let (mut aw, mut ah) = (w.div_ceil(64) * 64, h.div_ceil(64) * 64);
    if let Some(t) = &g.tex[i] {
        aw = aw.max(t.w);
        ah = ah.max(t.h);
    }
    let mut bind = D3D11_BIND_SHADER_RESOURCE.0 as u32;
    if alvo {
        bind |= D3D11_BIND_RENDER_TARGET.0 as u32;
    }
    let _ = copia;
    let desc = D3D11_TEXTURE2D_DESC { Width: aw, Height: ah, MipLevels: mips, ArraySize: 1, Format: fmt, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: bind, ..Default::default() };
    let mut t = None;
    d3d.CreateTexture2D(&desc, None, Some(&mut t))?;
    let t: ID3D11Texture2D = t.ok_or(Error::from(E_FAIL))?;
    let mut srv = None;
    d3d.CreateShaderResourceView(&t, None, Some(&mut srv))?;
    let mut niveis = Vec::new();
    for m in 0..mips {
        let sd = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: fmt,
            ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: m, MipLevels: 1 } },
        };
        let mut s = None;
        d3d.CreateShaderResourceView(&t, Some(&sd), Some(&mut s))?;
        let rtv = if alvo {
            let rd = D3D11_RENDER_TARGET_VIEW_DESC { Format: fmt, ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D, Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_RTV { MipSlice: m } } };
            let mut r = None;
            d3d.CreateRenderTargetView(&t, Some(&rd), Some(&mut r))?;
            r
        } else {
            None
        };
        niveis.push((s.ok_or(Error::from(E_FAIL))?, rtv));
    }
    g.tex[i] = Some(Tex { tex: t, w: aw, h: ah, srv: srv.ok_or(Error::from(E_FAIL))?, niveis, bmp: None });
    Ok(())
}

/// O contexto imediato é do processo inteiro (o dispositivo compartilhado): o Mission Control (palco_gpu) e o gênio
/// deixam nele a mistura pré-multiplicada e o rasterizador deles, e qualquer outro usuário pode deixar recorte
/// (scissor), corte de faces, profundidade ou estágios de geometria. Com a mistura ligada a saída acumulava o quadro
/// anterior; com recorte ou corte de faces as passadas não escreviam nada e desenhar() dizia "desenhado" sobre uma
/// textura vazia (a Central sem vidro, 18/12). Cada passada põe o estado inteiro de que precisa.
unsafe fn estado_limpo(ctx: &ID3D11DeviceContext, g: &Gpu) {
    ctx.OMSetBlendState(None, None, 0xFFFF_FFFF);
    ctx.OMSetDepthStencilState(None, 0);
    ctx.RSSetState(g.rs.as_ref());
    ctx.IASetInputLayout(None);
    ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ctx.GSSetShader(None, None);
    ctx.HSSetShader(None, None);
    ctx.DSSetShader(None, None);
    ctx.SOSetTargets(0, None, None);
    ctx.VSSetShader(g.vs.as_ref(), None);
    ctx.PSSetSamplers(0, Some(&[g.samp.clone()]));
    ctx.PSSetConstantBuffers(0, Some(&[g.cb.clone()]));
}
unsafe fn passada(ctx: &ID3D11DeviceContext, g: &Gpu, ps: &ID3D11PixelShader, src: &[Option<ID3D11ShaderResourceView>], dst: &ID3D11RenderTargetView, x: f32, y: f32, w: f32, h: f32, k: &Consts) {
    estado_limpo(ctx, g);
    ctx.OMSetRenderTargets(Some(&[None]), None);
    ctx.UpdateSubresource(g.cb.as_ref().unwrap(), 0, None, k as *const Consts as *const _, 0, 0);
    ctx.PSSetShaderResources(0, Some(src));
    ctx.OMSetRenderTargets(Some(&[Some(dst.clone())]), None);
    ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: x, TopLeftY: y, Width: w, Height: h, MinDepth: 0.0, MaxDepth: 1.0 }]));
    ctx.PSSetShader(ps, None);
    ctx.Draw(3, 0);
    ctx.PSSetShaderResources(0, Some(&[None, None]));
}

/// De onde vem o que fica atrás do vidro
pub enum Fundo<'a> {
    /// o que já está desenhado no alvo do contexto (o normal: a janela inteira)
    Alvo,
    /// quem chama desenha o fundo agora, nas mesmas coordenadas do contexto (a camada fica transparente fora)
    Desenhar(&'a mut dyn FnMut(&ID2D1DeviceContext)),
    /// uma textura do mesmo dispositivo (a tela montada do vidro real): o pixel p do alvo é o pixel p + `desvio` dela
    Textura { tex: &'a ID3D11Texture2D, desvio: (f32, f32) },
}

/// a escala (px por DIP) e o deslocamento (px) do contexto agora: a transformação vezes o DPI
unsafe fn escala(dc: &ID2D1DeviceContext) -> (f32, V2) {
    let mut m = windows::Foundation::Numerics::Matrix3x2::default();
    dc.GetTransform(&mut m);
    let (mut dx, mut dy) = (96.0f32, 96.0f32);
    dc.GetDpi(&mut dx, &mut dy);
    let k = dx / 96.0;
    (m.M11 * k, V2 { x: m.M31 * k, y: m.M32 * k })
}

/// Desenha o vidro `v` (em DIPs, nas coordenadas atuais do `dc`). `chave` != 0 mede o fundo para o claro/escuro
/// adaptável (a medida sai em `medida(chave)` um quadro ou dois depois). `false` = não deu (quem chamou desenha o
/// vidro do jeito de antes).
pub unsafe fn desenhar(dc: &ID2D1DeviceContext, v: &Vidro, mut fundo: Fundo, chave: u64) -> bool {
    let (s, o) = escala(dc);
    if s <= 0.0 {
        return false;
    }
    // as formas em pixels do ALVO: com o deslocamento do contexto (instancia subtrai a origem: px = x·s − o). Antes ia
    // V2::ZERO e o vidro saía sem o deslocamento: nas superfícies da Composição, que ficam num atlas e mudam de lugar
    // nele, o vidro do Dock caía fora da própria superfície (sumia) ou subia junto (a faixa de cima), conforme o
    // lugar no atlas a cada redesenho (o Dock piscando, 18/12)
    let Some(mut inst) = instancia(v, s, V2 { x: -o.x, y: -o.y }) else { return true };
    let r = ESTADO.with(|e| {
        let mut e = e.borrow_mut();
        if e.gpu.falhou {
            return Err(Error::from(E_FAIL));
        }
        let res = desenhar_em(&mut e, dc, &mut inst, s, o, v, &mut fundo, chave);
        if let Err(er) = &res {
            if e.erro.is_empty() {
                e.erro = format!("{:08X} {}", er.code().0 as u32, er.message());
            }
            // falha de dispositivo/textura: quem chamou desenha o de sempre neste quadro e o próximo tenta de novo
            // (só o shader recusado, em compilar, desiste de vez)
            if e.gpu.ps_vidro.is_none() {
                e.gpu.dev = None;
            }
            if let Some(m) = RECUSADO.with(|r| r.borrow_mut().take()) {
                e.erro = m;
                e.gpu.falhou = true;
            }
        }
        res
    });
    r.is_ok()
}

/// ID3D11Multithread::Enter até o fim do escopo (reentrante: o D2D entra de novo nos Flush)
struct Trava(Option<ID3D11Multithread>);
impl Trava {
    unsafe fn nova(d3d: &ID3D11Device) -> Self {
        let m = d3d.cast::<ID3D11Multithread>().ok().filter(|m| m.GetMultithreadProtected().as_bool());
        if let Some(m) = &m {
            m.Enter();
        }
        Trava(m)
    }
}
impl Drop for Trava {
    fn drop(&mut self) {
        if let Some(m) = &self.0 {
            unsafe { m.Leave() };
        }
    }
}
#[allow(clippy::too_many_arguments)]
unsafe fn desenhar_em(e: &mut Estado, dc: &ID2D1DeviceContext, inst: &mut Inst, s: f32, o: V2, v: &Vidro, fundo: &mut Fundo, chave: u64) -> Result<()> {
    // o alvo do contexto e a textura dele
    let alvo: ID2D1Bitmap1 = dc.GetTarget()?.cast()?;
    let sf = alvo.GetSurface()?;
    let alvo_tex: ID3D11Texture2D = sf.cast()?;
    let d3d: ID3D11Device = sf.GetDevice()?;
    let ctx = d3d.GetImmediateContext()?;
    // a sequência inteira de uma vez: a captura das janelas e o Media Engine usam o mesmo contexto de outras threads,
    // e entre duas chamadas nossas eles trocavam o alvo ou o shader
    let _trava = Trava::nova(&d3d);
    let mut ad = D3D11_TEXTURE2D_DESC::default();
    alvo_tex.GetDesc(&mut ad);
    preparar(&mut e.gpu, &d3d)?;
    // a área que o vidro cobre e a que ele lê (rust-glass glass_reach), em px do alvo
    let cobre = v.cobertura();
    let px = |x: f32, y: f32| (x * s + o.x, y * s + o.y);
    let (c0x, c0y) = px(cobre.left, cobre.top);
    let (c1x, c1y) = px(cobre.right, cobre.bottom);
    let bend = (inst.lente[2] + inst.lente[0] + 1.6 * inst.pinch[0]) * (1.0 + inst.disp[0].abs());
    let lod = (1.0f32 + inst.disp[1].max(14.0 * s) * 0.75).log2().ceil().clamp(0.0, (MIPS - 1) as f32);
    let reach = 4.0 * (1u32 << lod as u32) as f32 + inst.lente[1] * 0.8 + bend + 6.0 * s;
    let (tw, th) = (ad.Width as f32, ad.Height as f32);
    let x0 = (c0x - reach).floor().clamp(0.0, tw);
    let y0 = (c0y - reach).floor().clamp(0.0, th);
    let x1 = (c1x + reach).ceil().clamp(0.0, tw);
    let y1 = (c1y + reach).ceil().clamp(0.0, th);
    let (ow0, oh0) = ((c0x.floor()).clamp(0.0, tw), (c0y.floor()).clamp(0.0, th));
    let (ow1, oh1) = ((c1x.ceil()).clamp(0.0, tw), (c1y.ceil()).clamp(0.0, th));
    if x1 - x0 < 1.0 || y1 - y0 < 1.0 || ow1 - ow0 < 1.0 || oh1 - oh0 < 1.0 {
        return Ok(());
    }
    let (cw, ch) = ((x1 - x0) as u32, (y1 - y0) as u32);
    let fmt = DXGI_FORMAT_B8G8R8A8_UNORM;
    let g = &mut e.gpu;
    // 1. o fundo: a cópia do alvo, ou a camada que quem chamou desenhou
    let fonte_srv;
    let (fw, fh);
    let mut valido = [0.0f32, 0.0, cw as f32, ch as f32];
    match fundo {
        Fundo::Alvo => {
            dc.Flush(None, None)?;
            tex(g, &d3d, 0, cw, ch, ad.Format, 1, false, true)?;
            let t0 = g.tex[0].as_ref().unwrap();
            let caixa = D3D11_BOX { left: x0 as u32, top: y0 as u32, front: 0, right: x1 as u32, bottom: y1 as u32, back: 1 };
            ctx.CopySubresourceRegion(&t0.tex, 0, 0, 0, 0, &alvo_tex, 0, Some(&caixa));
            fonte_srv = t0.srv.clone();
            (fw, fh) = (t0.w, t0.h);
        }
        Fundo::Textura { tex: fonte, desvio } => {
            let mut fd = D3D11_TEXTURE2D_DESC::default();
            fonte.GetDesc(&mut fd);
            tex(g, &d3d, 0, cw, ch, fd.Format, 1, false, true)?;
            let t0 = g.tex[0].as_ref().unwrap();
            // a parte da textura que cai dentro dela (a beirada se repete na passada de cópia)
            let (fx0, fy0) = ((x0 + desvio.0).max(0.0), (y0 + desvio.1).max(0.0));
            let (fx1, fy1) = ((x1 + desvio.0).min(fd.Width as f32), (y1 + desvio.1).min(fd.Height as f32));
            if fx1 - fx0 < 1.0 || fy1 - fy0 < 1.0 {
                return Ok(());
            }
            let (dx0, dy0) = (fx0 - (x0 + desvio.0), fy0 - (y0 + desvio.1));
            let caixa = D3D11_BOX { left: fx0 as u32, top: fy0 as u32, front: 0, right: fx1 as u32, bottom: fy1 as u32, back: 1 };
            dc.Flush(None, None)?;
            ctx.CopySubresourceRegion(&t0.tex, 0, dx0 as u32, dy0 as u32, 0, *fonte, 0, Some(&caixa));
            valido = [dx0.floor(), dy0.floor(), dx0.floor() + (fx1 as u32 - fx0 as u32) as f32, dy0.floor() + (fy1 as u32 - fy0 as u32) as f32];
            fonte_srv = t0.srv.clone();
            (fw, fh) = (t0.w, t0.h);
        }
        Fundo::Desenhar(f) => {
            tex(g, &d3d, 4, cw, ch, fmt, 1, true, false)?;
            let t4 = g.tex[4].as_mut().unwrap();
            let dev = dc.GetDevice()?;
            if t4.bmp.as_ref().map(|(d, _)| d != &dev).unwrap_or(true) {
                let sf4: IDXGISurface = t4.tex.cast()?;
                let bp = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: fmt, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET, colorContext: std::mem::ManuallyDrop::new(None) };
                t4.bmp = Some((dev, dc.CreateBitmapFromDxgiSurface(&sf4, Some(&bp))?));
            }
            let bmp = t4.bmp.as_ref().unwrap().1.clone();
            let (mut dx, mut dy) = (96.0f32, 96.0f32);
            dc.GetDpi(&mut dx, &mut dy);
            let mut old = windows::Foundation::Numerics::Matrix3x2::default();
            dc.GetTransform(&mut old);
            // um segundo contexto do mesmo dispositivo: o principal pode estar dentro de camadas (PushLayer), onde
            // trocar o alvo não vale; pincéis e bitmaps do dispositivo servem nos dois
            let dev = dc.GetDevice()?;
            if g.dc2.as_ref().map(|(d, _)| d != &dev).unwrap_or(true) {
                g.dc2 = Some((dev.clone(), dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?));
            }
            let dc2 = g.dc2.as_ref().unwrap().1.clone();
            dc2.SetTarget(&bmp);
            dc2.SetDpi(96.0, 96.0);
            dc2.BeginDraw();
            dc2.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
            // as mesmas coordenadas do contexto, com a origem no canto da área lida
            let k = dx / 96.0;
            dc2.SetTransform(&windows::Foundation::Numerics::Matrix3x2 { M11: old.M11 * k, M12: old.M12 * k, M21: old.M21 * k, M22: old.M22 * k, M31: old.M31 * k - x0, M32: old.M32 * k - y0 });
            f(&dc2);
            let fim = dc2.EndDraw(None, None);
            dc2.SetTarget(None);
            fim?;
            let t4 = g.tex[4].as_ref().unwrap();
            fonte_srv = t4.srv.clone();
            (fw, fh) = (t4.w, t4.h);
        }
    }
    // 2. a cadeia: nível 0 (a cópia com a beirada repetida) e os níveis 1..5 pelo filtro tenda
    tex(g, &d3d, 1, cw, ch, fmt, MIPS, true, false)?;
    let g = &e.gpu;
    let cadeia = g.tex[1].as_ref().unwrap();
    let vs = g.vs.as_ref().unwrap();
    ctx.IASetInputLayout(None);
    ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ctx.VSSetShader(vs, None);
    ctx.PSSetSamplers(0, Some(&[g.samp.clone()]));
    ctx.PSSetConstantBuffers(0, Some(&[g.cb.clone()]));
    let mut k = Consts { inst: *inst, g0: [0.0; 4], g1: [0.0; 4], g2: [0.0; 4], g3: [0.0; 4] };
    k.g2 = [valido[0], valido[1], 0.0, inst.conta[1]];
    let base = BASE.with(|b| b.get());
    k.g1 = [base[0], base[1], base[2], 1.0];
    k.g3 = [valido[2], valido[3], 1.0 / fw as f32, 1.0 / fh as f32];
    passada(&ctx, g, g.ps_copia.as_ref().unwrap(), &[Some(fonte_srv.clone()), None], cadeia.niveis[0].1.as_ref().unwrap(), 0.0, 0.0, cadeia.w as f32, cadeia.h as f32, &k);
    for m in 1..MIPS as usize {
        let (dw, dh) = ((cadeia.w >> m).max(1), (cadeia.h >> m).max(1));
        k.g3 = [1.0 / dw as f32, 1.0 / dh as f32, 0.0, 0.0];
        passada(&ctx, g, g.ps_tenda.as_ref().unwrap(), &[Some(cadeia.niveis[m - 1].0.clone()), None], cadeia.niveis[m].1.as_ref().unwrap(), 0.0, 0.0, dw as f32, dh as f32, &k);
    }
    // 3. o vidro, nas coordenadas da área lida
    let desloca = |a: &mut [f32; 4], xy: bool| {
        a[0] -= x0;
        a[1] -= y0;
        if xy {
            a[2] -= x0;
            a[3] -= y0;
        }
    };
    let mut i2 = *inst;
    desloca(&mut i2.bounds, true);
    desloca(&mut i2.clip, true);
    for f in i2.formas.iter_mut() {
        f[0][0] -= x0;
        f[0][1] -= y0;
    }
    i2.pinch[2] -= x0;
    i2.pinch[3] -= y0;
    i2.brilho[0] -= x0;
    i2.brilho[1] -= y0;
    // o miolo em meia resolução (rust-glass `interior`): uma forma só, desfoque grande, e sobra lugar
    let mut meia = false;
    if i2.conta[0] as usize == 1 && i2.conta[1] < 0.5 && i2.disp[1] >= HALF_BLUR * s && i2.disp[3] > 0.0 {
        let f = i2.formas[0];
        let curve = i2.lente[1].max(i2.lente[3]).max(i2.pinch[1]).max(2.0 * s);
        let curve = if i2.maca[0] > 0.5 { curve.max(24.0 * s) } else { curve }; // the inner shadow goes deeper than the bevel
        let inset = curve + 8.0 * i2.aro[1].max(0.9) + 4.0 * s + 0.3 * f[1][0].max(f[1][1]);
        let r = [(f[0][0] - f[0][2] + inset).ceil(), (f[0][1] - f[0][3] + inset).ceil(), (f[0][0] + f[0][2] - inset).floor(), (f[0][1] + f[0][3] - inset).floor()];
        if r[2] - r[0] >= HALF_MIN && r[3] - r[1] >= HALF_MIN {
            i2.interior = r;
            meia = true;
        }
    }
    k.inst = i2;
    k.g0 = [cw as f32, ch as f32, cadeia.w as f32, cadeia.h as f32];
    // a luz do vidro: a do momento em que ele foi montado (parte dele, como no rust-glass)
    k.g1 = [v.luz.sin(), -v.luz.cos(), s, 0.0];
    let (sw, sh) = ((ow1 - ow0) as u32, (oh1 - oh0) as u32);
    let g = &mut e.gpu;
    tex(g, &d3d, 2, sw, sh, fmt, 1, true, false)?;
    let cadeia_srv = g.tex[1].as_ref().unwrap().srv.clone();
    let mut meia_srv = None;
    if meia {
        let r = k.inst.interior;
        let (hw, hh) = (((r[2] - r[0]) / 2.0).ceil() as u32 + 4, ((r[3] - r[1]) / 2.0).ceil() as u32 + 4);
        tex(g, &d3d, 3, hw, hh, fmt, 1, true, false)?;
        let g = &e.gpu;
        let t3 = g.tex[3].as_ref().unwrap();
        // ps_vidro com G2.z = 2: cada pixel cobre 2 x 2, a partir de 2 px antes do miolo
        k.g2 = [r[0] - 2.0, r[1] - 2.0, 2.0, 0.0];
        passada(&ctx, g, g.ps_vidro.as_ref().unwrap(), &[Some(cadeia_srv.clone()), None], t3.niveis[0].1.as_ref().unwrap(), 0.0, 0.0, hw as f32, hh as f32, &k);
        k.g3 = [t3.w as f32, t3.h as f32, 0.0, 0.0];
        meia_srv = Some(t3.niveis[0].0.clone());
    }
    let g = &e.gpu;
    let saida = g.tex[2].as_ref().unwrap();
    k.g2 = [ow0 - x0, oh0 - y0, 1.0, 0.0];
    passada(&ctx, g, g.ps_vidro.as_ref().unwrap(), &[Some(cadeia_srv.clone()), meia_srv], saida.niveis[0].1.as_ref().unwrap(), 0.0, 0.0, sw as f32, sh as f32, &k);
    // 4. a medida do fundo (stats.wgsl), lida um quadro depois sem esperar a placa
    if chave != 0 {
        medir(e, &d3d, &ctx, &k, chave)?;
    }
    ctx.OMSetRenderTargets(Some(&[None]), None);
    // 5. a saída de volta no contexto, por cima do que já está lá
    let g = &mut e.gpu;
    let saida = g.tex[2].as_mut().unwrap();
    let dev = dc.GetDevice()?;
    if saida.bmp.as_ref().map(|(d, _)| d != &dev).unwrap_or(true) {
        let sf2: IDXGISurface = saida.tex.cast()?;
        let bp = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: fmt, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_NONE, colorContext: std::mem::ManuallyDrop::new(None) };
        saida.bmp = Some((dev, dc.CreateBitmapFromDxgiSurface(&sf2, Some(&bp))?));
    }
    let bmp = saida.bmp.as_ref().unwrap().1.clone();
    let mut old = windows::Foundation::Numerics::Matrix3x2::default();
    dc.GetTransform(&mut old);
    let (mut dx, mut dy) = (96.0f32, 96.0f32);
    dc.GetDpi(&mut dx, &mut dy);
    let kk = 96.0 / dx;
    dc.SetTransform(&windows::Foundation::Numerics::Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: 0.0, M32: 0.0 });
    // a camada desfocada substitui o que estava ali (o shader já misturou com o nítido)
    let camada = inst.conta[1] > 0.5;
    if camada {
        dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
    }
    dc.DrawBitmap(&bmp, Some(&RectF { left: ow0 * kk, top: oh0 * kk, right: ow1 * kk, bottom: oh1 * kk }), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, Some(&RectF { left: 0.0, top: 0.0, right: sw as f32, bottom: sh as f32 }), None);
    if camada {
        dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
    }
    dc.SetTransform(&old);
    // a próxima peça reescreve as mesmas texturas: entrega esta já
    dc.Flush(None, None)?;
    Ok(())
}

unsafe fn medir(e: &mut Estado, d3d: &ID3D11Device, ctx: &ID3D11DeviceContext, k: &Consts, chave: u64) -> Result<()> {
    // lê as cópias prontas (sem esperar)
    for (st, ch, cheia) in e.gpu.leitura.iter_mut() {
        if !*cheia {
            continue;
        }
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        if ctx.Map(&*st, 0, D3D11_MAP_READ, D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32, Some(&mut m)).is_ok() {
            let v = std::slice::from_raw_parts(m.pData as *const f32, 2);
            let (mean, dev) = (v[0], v[1]);
            ctx.Unmap(&*st, 0);
            *cheia = false;
            if let Some(x) = e.medidas.iter_mut().find(|x| x.0 == *ch) {
                *x = (*ch, mean, dev);
            } else {
                if e.medidas.len() >= 64 {
                    e.medidas.remove(0);
                }
                e.medidas.push((*ch, mean, dev));
            }
        }
    }
    let g = &mut e.gpu;
    if g.medida.is_none() {
        let desc = D3D11_TEXTURE2D_DESC { Width: 1, Height: 1, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_R32G32_FLOAT, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32, ..Default::default() };
        let mut t = None;
        d3d.CreateTexture2D(&desc, None, Some(&mut t))?;
        let t: ID3D11Texture2D = t.ok_or(Error::from(E_FAIL))?;
        let mut r = None;
        d3d.CreateRenderTargetView(&t, None, Some(&mut r))?;
        g.medida = Some((t, r.ok_or(Error::from(E_FAIL))?));
        for _ in 0..4 {
            let sd = D3D11_TEXTURE2D_DESC { Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..desc };
            let mut st = None;
            d3d.CreateTexture2D(&sd, None, Some(&mut st))?;
            g.leitura.push((st.ok_or(Error::from(E_FAIL))?, 0, false));
        }
    }
    let i = g.prox_leitura % g.leitura.len();
    if g.leitura[i].2 {
        return Ok(()); // o anel está cheio: mede no próximo
    }
    g.prox_leitura += 1;
    let mut km = *k;
    // a área do corpo do vidro em px do fundo
    let b = km.inst.formas[0];
    km.g3 = [b[0][0] - b[0][2], b[0][1] - b[0][3], b[0][0] + b[0][2], b[0][1] + b[0][3]];
    let (t, rtv) = g.medida.clone().unwrap();
    let cadeia_srv = g.tex[1].as_ref().unwrap().srv.clone();
    passada(ctx, g, g.ps_medida.as_ref().unwrap(), &[Some(cadeia_srv), None], &rtv, 0.0, 0.0, 1.0, 1.0, &km);
    ctx.OMSetRenderTargets(Some(&[None]), None);
    ctx.CopyResource(&g.leitura[i].0, &t);
    g.leitura[i].1 = chave;
    g.leitura[i].2 = true;
    Ok(())
}

/// A última medida do fundo de `chave`: (luminância média, desvio)
pub fn medida(chave: u64) -> Option<(f32, f32)> {
    ESTADO.with(|e| e.borrow().medidas.iter().find(|x| x.0 == chave).map(|x| (x.1, x.2)))
}

/// o shader foi recusado nesta sessão (quem desenha em camadas volta ao desenho de sempre)
pub fn falhou() -> bool {
    ESTADO.with(|e| e.borrow().gpu.falhou)
}

/// o contexto tem um alvo do Direct3D (o vidro pela GPU funciona nele)
pub unsafe fn disponivel(dc: &ID2D1DeviceContext) -> bool {
    if ESTADO.with(|e| e.borrow().gpu.falhou) {
        return false;
    }
    dc.GetTarget().ok().and_then(|t| t.cast::<ID2D1Bitmap1>().ok()).and_then(|b| b.GetSurface().ok()).is_some()
}

/// Desfoca o que já está desenhado em `r` (o conteúdo de menus, popovers e diálogos entrando em foco: forming_blur do
/// rust-glass), com a presença `presence`
pub unsafe fn desfocar(dc: &ID2D1DeviceContext, r: RectF, raio: f32, blur: f32, presence: f32) -> bool {
    desfocar_revelando(dc, r, raio, blur, presence, 1.0)
}
/// `desfocar` com a revelação do conteúdo (a opacidade `mostrar`, 0..1) dentro da forma, para conteúdo que não pode
/// ficar numa camada de opacidade (o shader não lê camadas do D2D)
pub unsafe fn desfocar_revelando(dc: &ID2D1DeviceContext, r: RectF, raio: f32, blur: f32, presence: f32, mostrar: f32) -> bool {
    if (blur < 0.5 || presence <= 0.001) && mostrar >= 0.999 {
        return true;
    }
    let mut v = Vidro::new(r, crate::liquido::Corner::Radius(raio.max(0.0)), crate::liquido::Material::blur(blur.max(0.0))).presence(presence.max(0.002));
    v.camada = true;
    v.esconder = 1.0 - mostrar.clamp(0.0, 1.0);
    desenhar(dc, &v, Fundo::Alvo, 0)
}

/// o palco dos alvos sem Direct3D (HwndRenderTarget): um dispositivo próprio, o contexto do D2D nele e a textura
/// onde o fundo e o vidro são montados antes de voltar ao alvo pela CPU
struct Palco {
    d3d: ID3D11Device,
    dc: ID2D1DeviceContext,
    tex: Option<(ID3D11Texture2D, ID2D1Bitmap1, ID3D11Texture2D, u32, u32)>,
    /// o bitmap do alvo de quem chamou (refeito quando o alvo ou o tamanho muda)
    saida: Option<(ID2D1RenderTarget, ID2D1Bitmap, u32, u32)>,
    buf: Vec<u8>,
    /// vidros sem fundo próprio já prontos (botões parados): (chave, alvo, bitmap, destino em DIPs), os mais novos no fim
    prontos: Vec<(u64, ID2D1RenderTarget, ID2D1Bitmap, RectF)>,
}
thread_local! {
    static PALCO: RefCell<Option<Palco>> = const { RefCell::new(None) };
}
unsafe fn palco_novo() -> Result<Palco> {
    let d3d = match crate::gpu::compartilhado() {
        Some(d) => d,
        None => {
            let mut d = None;
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d), None, None)?;
            d.ok_or(Error::from(E_FAIL))?
        }
    };
    let f: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
    let dxgi: IDXGIDevice = d3d.cast()?;
    let dev = f.CreateDevice(&dxgi)?;
    let dc = dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
    Ok(Palco { d3d, dc, tex: None, saida: None, buf: Vec::new(), prontos: Vec::new() })
}

/// O vidro `v` num alvo sem Direct3D (o HwndRenderTarget do app2d): `fundo` desenha o que fica atrás dele (no
/// contexto que recebe, nas mesmas coordenadas do alvo, com pincéis criados nele), o shader monta o vidro numa
/// textura própria e o resultado volta ao alvo pela CPU (só a área do vidro, poucos KB). false = não deu.
pub unsafe fn desenhar_sem_d3d(rt: &ID2D1RenderTarget, v: &Vidro, fundo: &mut dyn FnMut(&ID2D1DeviceContext)) -> bool {
    desenhar_sem_d3d_em(rt, v, fundo, false)
}
/// O vidro `v` sobre a cor de baixo (`base`) só, num alvo sem Direct3D: o resultado fica guardado e o mesmo vidro
/// parado (botão sem mexer) volta da memória, sem a placa nem a volta pela CPU
pub unsafe fn desenhar_sem_d3d_parado(rt: &ID2D1RenderTarget, v: &Vidro) -> bool {
    desenhar_sem_d3d_em(rt, v, &mut |_| {}, true)
}
fn chave_vidro(rt: &ID2D1RenderTarget, v: &Vidro, s: f32) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut mix = |x: u64| {
        h ^= x;
        h = h.wrapping_mul(0x100_0000_01b3);
    };
    if let Some(i) = instancia(v, s, V2::ZERO) {
        let p = &i as *const Inst as *const u32;
        for k in 0..std::mem::size_of::<Inst>() / 4 {
            mix(unsafe { *p.add(k) } as u64);
        }
    }
    mix(windows::core::Interface::as_raw(rt) as u64);
    for c in BASE.with(|b| b.get()) {
        mix(c.to_bits() as u64);
    }
    mix(v.luz.to_bits() as u64);
    h
}
unsafe fn desenhar_sem_d3d_em(rt: &ID2D1RenderTarget, v: &Vidro, fundo: &mut dyn FnMut(&ID2D1DeviceContext), guardar: bool) -> bool {
    if guardar {
        let mut m = windows::Foundation::Numerics::Matrix3x2::default();
        rt.GetTransform(&mut m);
        let (mut dx, mut dy) = (96.0f32, 96.0f32);
        rt.GetDpi(&mut dx, &mut dy);
        let chave = chave_vidro(rt, v, m.M11 * dx / 96.0) ^ ((m.M31.to_bits() as u64) << 20) ^ (m.M32.to_bits() as u64);
        let achou = PALCO.with(|p| p.borrow().as_ref().and_then(|pc| pc.prontos.iter().find(|x| x.0 == chave && &x.1 == rt).map(|x| (x.2.clone(), x.3))));
        if let Some((b, d)) = achou {
            rt.SetTransform(&windows::Foundation::Numerics::Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: 0.0, M32: 0.0 });
            rt.DrawBitmap(&b, Some(&d), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None);
            rt.SetTransform(&m);
            return true;
        }
        GUARDAR.with(|g| g.set(Some(chave)));
    }
    let ok = desenhar_sem_d3d_cru(rt, v, fundo);
    GUARDAR.with(|g| g.set(None));
    ok
}
thread_local! {
    /// a chave em que o próximo resultado fica guardado (desenhar_sem_d3d_parado)
    static GUARDAR: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}
unsafe fn desenhar_sem_d3d_cru(rt: &ID2D1RenderTarget, v: &Vidro, fundo: &mut dyn FnMut(&ID2D1DeviceContext)) -> bool {
    let r = (|| -> Result<()> {
        let mut m = windows::Foundation::Numerics::Matrix3x2::default();
        rt.GetTransform(&mut m);
        let (mut dx, mut dy) = (96.0f32, 96.0f32);
        rt.GetDpi(&mut dx, &mut dy);
        let k = dx / 96.0;
        let s = m.M11 * k;
        let (ox, oy) = (m.M31 * k, m.M32 * k);
        let cob = v.cobertura();
        let marg = (v.material.refraction + v.material.outer_refraction + 1.6 * v.material.pinch) * s + 40.0 * s;
        let sz = rt.GetPixelSize();
        let x0 = (cob.left * s + ox - marg).floor().max(0.0);
        let y0 = (cob.top * s + oy - marg).floor().max(0.0);
        let x1 = (cob.right * s + ox + marg).ceil().min(sz.width as f32);
        let y1 = (cob.bottom * s + oy + marg).ceil().min(sz.height as f32);
        if x1 - x0 < 1.0 || y1 - y0 < 1.0 {
            return Ok(());
        }
        let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
        PALCO.with(|p| -> Result<()> {
            let mut p = p.borrow_mut();
            if p.is_none() {
                *p = Some(palco_novo()?);
            }
            let pc = p.as_mut().unwrap();
            if pc.tex.as_ref().map(|t| t.3 < w || t.4 < h).unwrap_or(true) {
                let (aw, ah) = (w.div_ceil(64) * 64, h.div_ceil(64) * 64);
                let desc = D3D11_TEXTURE2D_DESC { Width: aw, Height: ah, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32, ..Default::default() };
                let mut t = None;
                pc.d3d.CreateTexture2D(&desc, None, Some(&mut t))?;
                let t: ID3D11Texture2D = t.ok_or(Error::from(E_FAIL))?;
                let sd = D3D11_TEXTURE2D_DESC { Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..desc };
                let mut st = None;
                pc.d3d.CreateTexture2D(&sd, None, Some(&mut st))?;
                let sf: IDXGISurface = t.cast()?;
                let bp = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET, colorContext: std::mem::ManuallyDrop::new(None) };
                let bmp = pc.dc.CreateBitmapFromDxgiSurface(&sf, Some(&bp))?;
                pc.tex = Some((t, bmp, st.ok_or(Error::from(E_FAIL))?, aw, ah));
            }
            let (tex, bmp, st, _, _) = pc.tex.clone().unwrap();
            // o fundo e o vidro no palco, com a origem no canto da área
            let dc = pc.dc.clone();
            dc.SetTarget(&bmp);
            dc.SetDpi(96.0, 96.0);
            dc.BeginDraw();
            dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
            dc.SetTransform(&windows::Foundation::Numerics::Matrix3x2 { M11: s, M12: 0.0, M21: 0.0, M22: s, M31: ox - x0, M32: oy - y0 });
            fundo(&dc);
            let ok = desenhar(&dc, v, Fundo::Alvo, 0);
            let fim = dc.EndDraw(None, None);
            dc.SetTarget(None);
            fim?;
            if !ok {
                return Err(E_FAIL.into());
            }
            // de volta pela CPU
            let ctx = pc.d3d.GetImmediateContext()?;
            let caixa = D3D11_BOX { left: 0, top: 0, front: 0, right: w, bottom: h, back: 1 };
            ctx.CopySubresourceRegion(&st, 0, 0, 0, 0, &tex, 0, Some(&caixa));
            let mut mp = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut mp))?;
            let pitch = mp.RowPitch as usize;
            let n = w as usize * 4;
            pc.buf.resize(n * h as usize, 0);
            for y in 0..h as usize {
                std::ptr::copy_nonoverlapping((mp.pData as *const u8).add(y * pitch), pc.buf.as_mut_ptr().add(y * n), n);
            }
            ctx.Unmap(&st, 0);
            if pc.saida.as_ref().map(|(r0, _, bw, bh)| r0 != rt || *bw != w || *bh != h).unwrap_or(true) {
                let bp = D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0 };
                let b = rt.CreateBitmap(D2D_SIZE_U { width: w, height: h }, None, 0, &bp)?;
                pc.saida = Some((rt.clone(), b, w, h));
            }
            let b = pc.saida.as_ref().unwrap().1.clone();
            b.CopyFromMemory(None, pc.buf.as_ptr() as *const _, n as u32)?;
            let kk0 = 1.0 / k;
            let destino = RectF { left: x0 * kk0, top: y0 * kk0, right: x1 * kk0, bottom: y1 * kk0 };
            let b = if let Some(chave) = GUARDAR.with(|g| g.get()) {
                // um bitmap próprio para a memória (o da saída é reaproveitado no próximo vidro)
                let bp = D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0 };
                let novo = rt.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(pc.buf.as_ptr() as *const _), n as u32, &bp)?;
                if pc.prontos.len() >= 48 {
                    pc.prontos.remove(0);
                }
                pc.prontos.push((chave, rt.clone(), novo.clone(), destino));
                novo
            } else {
                b
            };
            let mut old = windows::Foundation::Numerics::Matrix3x2::default();
            rt.GetTransform(&mut old);
            rt.SetTransform(&windows::Foundation::Numerics::Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: 0.0, M32: 0.0 });
            let kk = 1.0 / k;
            rt.DrawBitmap(&b, Some(&RectF { left: x0 * kk, top: y0 * kk, right: x1 * kk, bottom: y1 * kk }), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None);
            rt.SetTransform(&old);
            Ok(())
        })
    })();
    r.is_ok()
}
