//! Terminal (src\terminal\main.cpp): o Terminal do macOS (perfil "Básico" escuro) rodando o PowerShell ou o cmd num
//! pseudoconsole (ConPTY). A saída VT (cores, cursor, apagar, rolar) vai para uma grade de células desenhada com
//! Direct2D. Barra de título do Mac com a pastinha azul e "Pasta — shell — 80×24" (a pasta vem do OSC 9;9).
//!   --cmd, --pasta X, --executar F.ps1 (como o C++)
//!   --foto saida.png: abre o shell sem mostrar a janela, roda um comando de exemplo, salva a foto e fecha.
#![windows_subsystem = "windows"]

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};

use comum::app2d::{self, d2d, dw, message_box, salvar_png, screen_to_client, wheel_delta};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::Console::*;
use comum::windows::Win32::System::Environment::{FreeEnvironmentStringsW, GetEnvironmentStringsW};
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::System::Pipes::CreatePipe;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use comum::windows::Win32::UI::HiDpi::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

const TITLE_H: f32 = 28.0;
const PAD_X: f32 = 5.0;
const PAD_Y: f32 = 4.0;
const FONT_PT: f32 = 12.0;
const SCROLLBACK: usize = 10000;
const WM_TERM_OUTPUT: u32 = WM_APP + 1;
const WM_TERM_EXIT: u32 = WM_APP + 2;
const WM_FOTO_CMD: u32 = WM_APP + 3;
/// --foto: a pasta e a sessão de exemplo (usuário "Alex"), nunca a pasta nem os arquivos de quem tira a foto
const FOTO_PASTA: &str = "C:\\Users\\Alex";
const FOTO_SESSAO: &str = concat!(
    "PS C:\\Users\\Alex> ls\r\n",
    "\r\n",
    "    Directory: C:\\Users\\Alex\r\n",
    "\r\n",
    "\x1b[32;1mMode                 LastWriteTime         Length Name\x1b[0m\r\n",
    "\x1b[32;1m----                 -------------         ------ ----\x1b[0m\r\n",
    "d-r---         12/7/2026   9:41 AM                Desktop\r\n",
    "d-r---         12/7/2026   9:41 AM                Documents\r\n",
    "d-r---         12/7/2026   9:41 AM                Downloads\r\n",
    "d-r---         12/7/2026   9:41 AM                Music\r\n",
    "d-r---         12/7/2026   9:41 AM                Pictures\r\n",
    "d-r---         12/7/2026   9:41 AM                Videos\r\n",
    "\r\n",
    "PS C:\\Users\\Alex> ",
);

// cores do perfil "Básico" escuro do Terminal (16 cores ANSI do macOS)
const ANSI: [u32; 16] = [0x000000, 0x990000, 0x00A600, 0x999900, 0x0000B2, 0xB200B2, 0x00A6B2, 0xBFBFBF, 0x666666, 0xE50000, 0x00D900, 0xE5E500, 0x0000FF, 0xE500E5, 0x00E5E5, 0xE5E5E5];
const DEF_FG: u32 = 0xF2F2F2;
const DEF_BG: u32 = 0x1E1E1E;
const F_DEFAULT: u32 = 0xFF000000;

const A_BOLD: u8 = 1;
const A_UNDER: u8 = 2;
const A_INV: u8 = 4;
const A_ITAL: u8 = 8;
const A_DIM: u8 = 16;
const A_WIDE2: u8 = 32;

#[derive(Clone, Copy, PartialEq)]
struct Cell {
    ch: char,
    fg: u32,
    bg: u32,
    attr: u8,
}
impl Default for Cell {
    fn default() -> Self {
        Cell { ch: ' ', fg: F_DEFAULT, bg: F_DEFAULT, attr: 0 }
    }
}
type Line = Vec<Cell>;

// Widths must match tmux/conhost or the cursor drifts: East Asian Width W/F = 2, combining marks = 0 (Unicode 16 tables).
const LARGOS: &[(u32, u32)] = &[
    (0x1100, 0x115F), (0x231A, 0x231B), (0x2329, 0x232A), (0x23E9, 0x23EC), (0x23F0, 0x23F0), (0x23F3, 0x23F3), (0x25FD, 0x25FE), (0x2614, 0x2615),
    (0x2630, 0x2637), (0x2648, 0x2653), (0x267F, 0x267F), (0x268A, 0x268F), (0x2693, 0x2693), (0x26A1, 0x26A1), (0x26AA, 0x26AB), (0x26BD, 0x26BE),
    (0x26C4, 0x26C5), (0x26CE, 0x26CE), (0x26D4, 0x26D4), (0x26EA, 0x26EA), (0x26F2, 0x26F3), (0x26F5, 0x26F5), (0x26FA, 0x26FA), (0x26FD, 0x26FD),
    (0x2705, 0x2705), (0x270A, 0x270B), (0x2728, 0x2728), (0x274C, 0x274C), (0x274E, 0x274E), (0x2753, 0x2755), (0x2757, 0x2757), (0x2795, 0x2797),
    (0x27B0, 0x27B0), (0x27BF, 0x27BF), (0x2B1B, 0x2B1C), (0x2B50, 0x2B50), (0x2B55, 0x2B55), (0x2E80, 0x2E99), (0x2E9B, 0x2EF3), (0x2F00, 0x2FD5),
    (0x2FF0, 0x303E), (0x3041, 0x3096), (0x3099, 0x30FF), (0x3105, 0x312F), (0x3131, 0x318E), (0x3190, 0x31E5), (0x31EF, 0x321E), (0x3220, 0x3247),
    (0x3250, 0xA48C), (0xA490, 0xA4C6), (0xA960, 0xA97C), (0xAC00, 0xD7A3), (0xF900, 0xFAFF), (0xFE10, 0xFE19), (0xFE30, 0xFE52), (0xFE54, 0xFE66),
    (0xFE68, 0xFE6B), (0xFF01, 0xFF60), (0xFFE0, 0xFFE6), (0x16FE0, 0x16FE4), (0x16FF0, 0x16FF1), (0x17000, 0x187F7), (0x18800, 0x18CD5), (0x18CFF, 0x18D08),
    (0x1AFF0, 0x1AFF3), (0x1AFF5, 0x1AFFB), (0x1AFFD, 0x1AFFE), (0x1B000, 0x1B122), (0x1B132, 0x1B132), (0x1B150, 0x1B152), (0x1B155, 0x1B155), (0x1B164, 0x1B167),
    (0x1B170, 0x1B2FB), (0x1D300, 0x1D356), (0x1D360, 0x1D376), (0x1F004, 0x1F004), (0x1F0CF, 0x1F0CF), (0x1F18E, 0x1F18E), (0x1F191, 0x1F19A), (0x1F200, 0x1F202),
    (0x1F210, 0x1F23B), (0x1F240, 0x1F248), (0x1F250, 0x1F251), (0x1F260, 0x1F265), (0x1F300, 0x1F320), (0x1F32D, 0x1F335), (0x1F337, 0x1F37C), (0x1F37E, 0x1F393),
    (0x1F3A0, 0x1F3CA), (0x1F3CF, 0x1F3D3), (0x1F3E0, 0x1F3F0), (0x1F3F4, 0x1F3F4), (0x1F3F8, 0x1F43E), (0x1F440, 0x1F440), (0x1F442, 0x1F4FC), (0x1F4FF, 0x1F53D),
    (0x1F54B, 0x1F54E), (0x1F550, 0x1F567), (0x1F57A, 0x1F57A), (0x1F595, 0x1F596), (0x1F5A4, 0x1F5A4), (0x1F5FB, 0x1F64F), (0x1F680, 0x1F6C5), (0x1F6CC, 0x1F6CC),
    (0x1F6D0, 0x1F6D2), (0x1F6D5, 0x1F6D7), (0x1F6DC, 0x1F6DF), (0x1F6EB, 0x1F6EC), (0x1F6F4, 0x1F6FC), (0x1F7E0, 0x1F7EB), (0x1F7F0, 0x1F7F0), (0x1F90C, 0x1F93A),
    (0x1F93C, 0x1F945), (0x1F947, 0x1F9FF), (0x1FA70, 0x1FA7C), (0x1FA80, 0x1FA89), (0x1FA8F, 0x1FAC6), (0x1FACE, 0x1FADC), (0x1FADF, 0x1FAE9), (0x1FAF0, 0x1FAF8),
    (0x20000, 0x2FFFD), (0x30000, 0x3FFFD),
];
const ZERO: &[(u32, u32)] = &[
    (0x300, 0x36F), (0x483, 0x489), (0x591, 0x5BD), (0x5BF, 0x5BF), (0x5C1, 0x5C2), (0x5C4, 0x5C5), (0x5C7, 0x5C7), (0x610, 0x61A),
    (0x64B, 0x65F), (0x670, 0x670), (0x6D6, 0x6DC), (0x6DF, 0x6E4), (0x6E7, 0x6E8), (0x6EA, 0x6ED), (0x711, 0x711), (0x730, 0x74A),
    (0x7A6, 0x7B0), (0x7EB, 0x7F3), (0x7FD, 0x7FD), (0x816, 0x819), (0x81B, 0x823), (0x825, 0x827), (0x829, 0x82D), (0x859, 0x85B),
    (0x897, 0x89F), (0x8CA, 0x8E1), (0x8E3, 0x902), (0x93A, 0x93A), (0x93C, 0x93C), (0x941, 0x948), (0x94D, 0x94D), (0x951, 0x957),
    (0x962, 0x963), (0x981, 0x981), (0x9BC, 0x9BC), (0x9C1, 0x9C4), (0x9CD, 0x9CD), (0x9E2, 0x9E3), (0x9FE, 0x9FE), (0xA01, 0xA02),
    (0xA3C, 0xA3C), (0xA41, 0xA42), (0xA47, 0xA48), (0xA4B, 0xA4D), (0xA51, 0xA51), (0xA70, 0xA71), (0xA75, 0xA75), (0xA81, 0xA82),
    (0xABC, 0xABC), (0xAC1, 0xAC5), (0xAC7, 0xAC8), (0xACD, 0xACD), (0xAE2, 0xAE3), (0xAFA, 0xAFF), (0xB01, 0xB01), (0xB3C, 0xB3C),
    (0xB3F, 0xB3F), (0xB41, 0xB44), (0xB4D, 0xB4D), (0xB55, 0xB56), (0xB62, 0xB63), (0xB82, 0xB82), (0xBC0, 0xBC0), (0xBCD, 0xBCD),
    (0xC00, 0xC00), (0xC04, 0xC04), (0xC3C, 0xC3C), (0xC3E, 0xC40), (0xC46, 0xC48), (0xC4A, 0xC4D), (0xC55, 0xC56), (0xC62, 0xC63),
    (0xC81, 0xC81), (0xCBC, 0xCBC), (0xCBF, 0xCBF), (0xCC6, 0xCC6), (0xCCC, 0xCCD), (0xCE2, 0xCE3), (0xD00, 0xD01), (0xD3B, 0xD3C),
    (0xD41, 0xD44), (0xD4D, 0xD4D), (0xD62, 0xD63), (0xD81, 0xD81), (0xDCA, 0xDCA), (0xDD2, 0xDD4), (0xDD6, 0xDD6), (0xE31, 0xE31),
    (0xE34, 0xE3A), (0xE47, 0xE4E), (0xEB1, 0xEB1), (0xEB4, 0xEBC), (0xEC8, 0xECE), (0xF18, 0xF19), (0xF35, 0xF35), (0xF37, 0xF37),
    (0xF39, 0xF39), (0xF71, 0xF7E), (0xF80, 0xF84), (0xF86, 0xF87), (0xF8D, 0xF97), (0xF99, 0xFBC), (0xFC6, 0xFC6), (0x102D, 0x1030),
    (0x1032, 0x1037), (0x1039, 0x103A), (0x103D, 0x103E), (0x1058, 0x1059), (0x105E, 0x1060), (0x1071, 0x1074), (0x1082, 0x1082), (0x1085, 0x1086),
    (0x108D, 0x108D), (0x109D, 0x109D), (0x1160, 0x11FF), (0x135D, 0x135F), (0x1712, 0x1714), (0x1732, 0x1733), (0x1752, 0x1753), (0x1772, 0x1773),
    (0x17B4, 0x17B5), (0x17B7, 0x17BD), (0x17C6, 0x17C6), (0x17C9, 0x17D3), (0x17DD, 0x17DD), (0x180B, 0x180D), (0x180F, 0x180F), (0x1885, 0x1886),
    (0x18A9, 0x18A9), (0x1920, 0x1922), (0x1927, 0x1928), (0x1932, 0x1932), (0x1939, 0x193B), (0x1A17, 0x1A18), (0x1A1B, 0x1A1B), (0x1A56, 0x1A56),
    (0x1A58, 0x1A5E), (0x1A60, 0x1A60), (0x1A62, 0x1A62), (0x1A65, 0x1A6C), (0x1A73, 0x1A7C), (0x1A7F, 0x1A7F), (0x1AB0, 0x1ACE), (0x1B00, 0x1B03),
    (0x1B34, 0x1B34), (0x1B36, 0x1B3A), (0x1B3C, 0x1B3C), (0x1B42, 0x1B42), (0x1B6B, 0x1B73), (0x1B80, 0x1B81), (0x1BA2, 0x1BA5), (0x1BA8, 0x1BA9),
    (0x1BAB, 0x1BAD), (0x1BE6, 0x1BE6), (0x1BE8, 0x1BE9), (0x1BED, 0x1BED), (0x1BEF, 0x1BF1), (0x1C2C, 0x1C33), (0x1C36, 0x1C37), (0x1CD0, 0x1CD2),
    (0x1CD4, 0x1CE0), (0x1CE2, 0x1CE8), (0x1CED, 0x1CED), (0x1CF4, 0x1CF4), (0x1CF8, 0x1CF9), (0x1DC0, 0x1DFF), (0x200B, 0x200D), (0x2060, 0x2060),
    (0x20D0, 0x20F0), (0x2CEF, 0x2CF1), (0x2D7F, 0x2D7F), (0x2DE0, 0x2DFF), (0x302A, 0x302D), (0x3099, 0x309A), (0xA66F, 0xA672), (0xA674, 0xA67D),
    (0xA69E, 0xA69F), (0xA6F0, 0xA6F1), (0xA802, 0xA802), (0xA806, 0xA806), (0xA80B, 0xA80B), (0xA825, 0xA826), (0xA82C, 0xA82C), (0xA8C4, 0xA8C5),
    (0xA8E0, 0xA8F1), (0xA8FF, 0xA8FF), (0xA926, 0xA92D), (0xA947, 0xA951), (0xA980, 0xA982), (0xA9B3, 0xA9B3), (0xA9B6, 0xA9B9), (0xA9BC, 0xA9BD),
    (0xA9E5, 0xA9E5), (0xAA29, 0xAA2E), (0xAA31, 0xAA32), (0xAA35, 0xAA36), (0xAA43, 0xAA43), (0xAA4C, 0xAA4C), (0xAA7C, 0xAA7C), (0xAAB0, 0xAAB0),
    (0xAAB2, 0xAAB4), (0xAAB7, 0xAAB8), (0xAABE, 0xAABF), (0xAAC1, 0xAAC1), (0xAAEC, 0xAAED), (0xAAF6, 0xAAF6), (0xABE5, 0xABE5), (0xABE8, 0xABE8),
    (0xABED, 0xABED), (0xFB1E, 0xFB1E), (0xFE00, 0xFE0F), (0xFE20, 0xFE2F), (0xFEFF, 0xFEFF), (0x101FD, 0x101FD), (0x102E0, 0x102E0), (0x10376, 0x1037A),
    (0x10A01, 0x10A03), (0x10A05, 0x10A06), (0x10A0C, 0x10A0F), (0x10A38, 0x10A3A), (0x10A3F, 0x10A3F), (0x10AE5, 0x10AE6), (0x10D24, 0x10D27), (0x10D69, 0x10D6D),
    (0x10EAB, 0x10EAC), (0x10EFC, 0x10EFF), (0x10F46, 0x10F50), (0x10F82, 0x10F85), (0x11001, 0x11001), (0x11038, 0x11046), (0x11070, 0x11070), (0x11073, 0x11074),
    (0x1107F, 0x11081), (0x110B3, 0x110B6), (0x110B9, 0x110BA), (0x110C2, 0x110C2), (0x11100, 0x11102), (0x11127, 0x1112B), (0x1112D, 0x11134), (0x11173, 0x11173),
    (0x11180, 0x11181), (0x111B6, 0x111BE), (0x111C9, 0x111CC), (0x111CF, 0x111CF), (0x1122F, 0x11231), (0x11234, 0x11234), (0x11236, 0x11237), (0x1123E, 0x1123E),
    (0x11241, 0x11241), (0x112DF, 0x112DF), (0x112E3, 0x112EA), (0x11300, 0x11301), (0x1133B, 0x1133C), (0x11340, 0x11340), (0x11366, 0x1136C), (0x11370, 0x11374),
    (0x113BB, 0x113C0), (0x113CE, 0x113CE), (0x113D0, 0x113D0), (0x113D2, 0x113D2), (0x113E1, 0x113E2), (0x11438, 0x1143F), (0x11442, 0x11444), (0x11446, 0x11446),
    (0x1145E, 0x1145E), (0x114B3, 0x114B8), (0x114BA, 0x114BA), (0x114BF, 0x114C0), (0x114C2, 0x114C3), (0x115B2, 0x115B5), (0x115BC, 0x115BD), (0x115BF, 0x115C0),
    (0x115DC, 0x115DD), (0x11633, 0x1163A), (0x1163D, 0x1163D), (0x1163F, 0x11640), (0x116AB, 0x116AB), (0x116AD, 0x116AD), (0x116B0, 0x116B5), (0x116B7, 0x116B7),
    (0x1171D, 0x1171D), (0x1171F, 0x1171F), (0x11722, 0x11725), (0x11727, 0x1172B), (0x1182F, 0x11837), (0x11839, 0x1183A), (0x1193B, 0x1193C), (0x1193E, 0x1193E),
    (0x11943, 0x11943), (0x119D4, 0x119D7), (0x119DA, 0x119DB), (0x119E0, 0x119E0), (0x11A01, 0x11A0A), (0x11A33, 0x11A38), (0x11A3B, 0x11A3E), (0x11A47, 0x11A47),
    (0x11A51, 0x11A56), (0x11A59, 0x11A5B), (0x11A8A, 0x11A96), (0x11A98, 0x11A99), (0x11C30, 0x11C36), (0x11C38, 0x11C3D), (0x11C3F, 0x11C3F), (0x11C92, 0x11CA7),
    (0x11CAA, 0x11CB0), (0x11CB2, 0x11CB3), (0x11CB5, 0x11CB6), (0x11D31, 0x11D36), (0x11D3A, 0x11D3A), (0x11D3C, 0x11D3D), (0x11D3F, 0x11D45), (0x11D47, 0x11D47),
    (0x11D90, 0x11D91), (0x11D95, 0x11D95), (0x11D97, 0x11D97), (0x11EF3, 0x11EF4), (0x11F00, 0x11F01), (0x11F36, 0x11F3A), (0x11F40, 0x11F40), (0x11F42, 0x11F42),
    (0x11F5A, 0x11F5A), (0x13440, 0x13440), (0x13447, 0x13455), (0x1611E, 0x16129), (0x1612D, 0x1612F), (0x16AF0, 0x16AF4), (0x16B30, 0x16B36), (0x16F4F, 0x16F4F),
    (0x16F8F, 0x16F92), (0x16FE4, 0x16FE4), (0x1BC9D, 0x1BC9E), (0x1CF00, 0x1CF2D), (0x1CF30, 0x1CF46), (0x1D167, 0x1D169), (0x1D17B, 0x1D182), (0x1D185, 0x1D18B),
    (0x1D1AA, 0x1D1AD), (0x1D242, 0x1D244), (0x1DA00, 0x1DA36), (0x1DA3B, 0x1DA6C), (0x1DA75, 0x1DA75), (0x1DA84, 0x1DA84), (0x1DA9B, 0x1DA9F), (0x1DAA1, 0x1DAAF),
    (0x1E000, 0x1E006), (0x1E008, 0x1E018), (0x1E01B, 0x1E021), (0x1E023, 0x1E024), (0x1E026, 0x1E02A), (0x1E08F, 0x1E08F), (0x1E130, 0x1E136), (0x1E2AE, 0x1E2AE),
    (0x1E2EC, 0x1E2EF), (0x1E4EC, 0x1E4EF), (0x1E5EE, 0x1E5EF), (0x1E8D0, 0x1E8D6), (0x1E944, 0x1E94A), (0xE0100, 0xE01EF),
];
fn char_width(c: char) -> i32 {
    let c = c as u32;
    if c < 0x300 {
        return 1;
    }
    let em = |t: &[(u32, u32)]| t.binary_search_by(|&(a, b)| if b < c { std::cmp::Ordering::Less } else if a > c { std::cmp::Ordering::Greater } else { std::cmp::Ordering::Equal }).is_ok();
    if em(ZERO) {
        0
    } else if em(LARGOS) {
        2
    } else {
        1
    }
}

#[test]
fn char_width_matches_tmux() {
    for (c, w) in [('a', 1), ('\u{301}', 0), ('中', 2), ('한', 2), ('😀', 2), ('✅', 2), ('⏺', 1), ('✻', 1), ('▛', 1), ('\u{e0a0}', 1)] {
        assert_eq!(char_width(c), w, "{c:?}");
    }
}

// ---------------------------------------------------------------------------
// tela (grade de células) e o intérprete VT
#[derive(Default)]
struct Screen {
    cols: i32,
    rows: i32,
    main: Vec<Line>,
    alt: Vec<Line>,
    use_alt: bool,
    history: VecDeque<Line>,
    cx: i32,
    cy: i32,
    saved_x: i32,
    saved_y: i32,
    pending_wrap: bool,
    cursor_visible: bool,
    auto_wrap: bool,
    app_cursor: bool,
    bracketed_paste: bool,
    mouse: u16,
    mouse_sgr: bool,
    top: i32,
    bottom: i32,
    pen: Cell,
    title: String,
    cwd: String,
}
impl Screen {
    fn buf(&mut self) -> &mut Vec<Line> {
        if self.use_alt {
            &mut self.alt
        } else {
            &mut self.main
        }
    }
    fn blank(&self) -> Line {
        vec![Cell { bg: self.pen.bg, ..Default::default() }; self.cols as usize]
    }
    fn init(&mut self, c: i32, r: i32) {
        self.cols = c;
        self.rows = r;
        self.main = vec![vec![Cell::default(); c as usize]; r as usize];
        self.alt = self.main.clone();
        self.top = 0;
        self.bottom = r - 1;
        self.cx = 0;
        self.cy = 0;
        self.cursor_visible = true;
        self.auto_wrap = true;
    }
    fn push(&mut self, l: Line) {
        self.history.push_back(l);
        if self.history.len() > SCROLLBACK {
            self.history.pop_front();
        }
    }
    fn resize(&mut self, c: i32, r: i32) {
        let (cu, ru) = (c as usize, r as usize);
        for l in self.history.iter_mut() {
            l.resize(cu, Cell::default());
        }
        for keep in [true, false] {
            let mut b = std::mem::take(if keep { &mut self.main } else { &mut self.alt });
            for l in b.iter_mut() {
                l.resize(cu, Cell::default());
            }
            if ru < b.len() {
                // encolheu: primeiro as vazias embaixo do cursor, depois as de cima vão para o histórico
                let mut drop = b.len() - ru;
                let below = (b.len() as i32 - 1 - self.cy).max(0) as usize;
                let from_bottom = drop.min(below);
                b.truncate(b.len() - from_bottom);
                drop -= from_bottom;
                for _ in 0..drop {
                    let l = b.remove(0);
                    if keep {
                        self.push(l);
                    }
                }
                if keep {
                    self.cy = (self.cy - drop as i32).max(0);
                }
            }
            while b.len() < ru {
                b.push(vec![Cell::default(); cu]);
            }
            if keep {
                self.main = b;
            } else {
                self.alt = b;
            }
        }
        self.cols = c;
        self.rows = r;
        self.top = 0;
        self.bottom = r - 1;
        self.cx = self.cx.min(c - 1);
        self.cy = self.cy.min(r - 1);
        self.pending_wrap = false;
    }
    fn restore_cursor(&mut self) {
        // The screen may have shrunk since ESC 7 or entry to the alternate buffer.
        self.cx = self.saved_x.clamp(0, self.cols - 1);
        self.cy = self.saved_y.clamp(0, self.rows - 1);
        self.pending_wrap = false;
    }
    fn scroll_up(&mut self, n: i32) {
        for _ in 0..n.min(self.bottom - self.top + 1) {
            let (t, b) = (self.top as usize, self.bottom as usize);
            if t == 0 && !self.use_alt {
                let l = self.main[t].clone();
                self.push(l);
            }
            let blank = self.blank();
            let buf = self.buf();
            buf.remove(t);
            buf.insert(b, blank);
        }
    }
    fn scroll_down(&mut self, n: i32) {
        for _ in 0..n.min(self.bottom - self.top + 1) {
            let (t, b) = (self.top as usize, self.bottom as usize);
            let blank = self.blank();
            let buf = self.buf();
            buf.remove(b);
            buf.insert(t, blank);
        }
    }
    fn line_feed(&mut self) {
        if self.cy == self.bottom {
            self.scroll_up(1);
        } else if self.cy < self.rows - 1 {
            self.cy += 1;
        }
    }
    fn put(&mut self, ch: char) {
        let w_ = char_width(ch);
        if w_ == 0 {
            return;
        }
        if self.pending_wrap && self.auto_wrap {
            self.cx = 0;
            self.line_feed();
            self.pending_wrap = false;
        }
        if w_ == 2 && self.cx == self.cols - 1 && self.auto_wrap {
            let (x, y, pen) = (self.cx as usize, self.cy as usize, self.pen);
            self.buf()[y][x] = Cell { ch: ' ', ..pen };
            self.cx = 0;
            self.line_feed();
        }
        let (x, y, pen, cols) = (self.cx as usize, self.cy as usize, self.pen, self.cols as usize);
        let l = &mut self.buf()[y];
        l[x] = Cell { ch, ..pen };
        if w_ == 2 && x + 1 < cols {
            l[x + 1] = Cell { ch: ' ', attr: pen.attr | A_WIDE2, ..pen };
        }
        self.cx += w_;
        if self.cx >= self.cols {
            self.cx = self.cols - 1;
            self.pending_wrap = true;
        }
    }
    fn erase_in_line(&mut self, mode: i32) {
        let (cx, cy, cols, bg) = (self.cx, self.cy as usize, self.cols, self.pen.bg);
        let (a, b) = (if mode == 0 { cx } else { 0 }, if mode == 1 { cx } else { cols - 1 });
        let l = &mut self.buf()[cy];
        for i in a..=b.min(cols - 1) {
            l[i as usize] = Cell { bg, ..Default::default() };
        }
    }
    fn erase_in_display(&mut self, mode: i32) {
        if mode == 3 {
            self.history.clear();
            return;
        }
        let blank = self.blank();
        let (cy, rows) = (self.cy as usize, self.rows as usize);
        match mode {
            0 => {
                self.erase_in_line(0);
                for y in cy + 1..rows {
                    self.buf()[y] = blank.clone();
                }
            }
            1 => {
                self.erase_in_line(1);
                for y in 0..cy {
                    self.buf()[y] = blank.clone();
                }
            }
            _ => {
                for y in 0..rows {
                    self.buf()[y] = blank.clone();
                }
            }
        }
    }
}

#[derive(Default, PartialEq, Clone, Copy)]
enum St {
    #[default]
    Ground,
    Esc,
    Csi,
    IgnoreCsi,
    Osc,
    OscEsc,
    Charset,
}
#[derive(Default)]
struct Parser {
    st: St,
    params: String,
    privc: u8,
    inter: bool,
    osc: Vec<u8>,
    utf8: Vec<u8>,
    need: i32,
}

struct App {
    hwnd: HWND,
    scr: Screen,
    ps: Parser,
    reply: String,
    rt: Option<ID2D1RenderTarget>,
    hrt: Option<ID2D1HwndRenderTarget>,
    tf_mono: IDWriteTextFormat,
    tf_mono_b: IDWriteTextFormat,
    tf_title: IDWriteTextFormat,
    cw: f32,
    ch: f32,
    base: f32,
    active: bool,
    hover_lights: bool,
    mouse_last: POINT,
    mouse_down: bool,
    shown: bool,
    view: i32,
    selecting: bool,
    has_sel: bool,
    sel_a: POINT,
    sel_b: POINT,
    is_cmd: bool,
    shell_name: String,
    run: String,
    pc: HPCON,
    input: Option<SyncSender<PendingInput>>,
    output: Option<OutputPump>,
    proc_: Option<std::sync::Arc<ChildHandle>>,
    high: u16,
    foto: Option<String>,
}
static A: Global<Option<App>> = Global::new(None);
fn a() -> &'static mut App {
    A.get().as_mut().unwrap()
}
// Backpressure stops ConPTY when the UI cannot keep up, without losing UTF-8 or escape sequences.
const OUTPUT_CHUNK: usize = 4096;
const OUTPUT_SLOTS: usize = 64;
const OUTPUT_TIMER: usize = 10;
const OUTPUT_SLICE: usize = 128;

struct ChildHandle(isize);
impl Drop for ChildHandle {
    fn drop(&mut self) {
        unsafe { let _ = CloseHandle(HANDLE(self.0 as *mut c_void)); }
    }
}

struct OutputPump {
    rx: Receiver<Vec<u8>>,
    chunk: Vec<u8>,
    offset: usize,
    timed: bool,
}
impl OutputPump {
    fn new(rx: Receiver<Vec<u8>>) -> Self {
        Self { rx, chunk: Vec::new(), offset: 0, timed: false }
    }

    // Always make progress. Leave the unread suffix intact across UI turns.
    fn drain(&mut self, mut consume: impl FnMut(&[u8]), expired: impl Fn() -> bool) -> bool {
        let mut processed = 0;
        loop {
            if self.offset == self.chunk.len() {
                let Ok(next) = self.rx.try_recv() else { return false };
                self.chunk = next;
                self.offset = 0;
            }
            let end = (self.offset + OUTPUT_SLICE).min(self.chunk.len());
            consume(&self.chunk[self.offset..end]);
            processed += end - self.offset;
            self.offset = end;
            if processed >= OUTPUT_CHUNK * 4 || expired() { return true; }
        }
    }
}

static JANELA: AtomicIsize = AtomicIsize::new(0);
// o próximo WM_CHAR é de um atalho Ctrl+letra que o Terminal já tratou (issue #300: o 0x16 do Ctrl+V ia ao PSReadLine,
// que colava de novo)
static COME_CHAR: AtomicBool = AtomicBool::new(false);
fn janela() -> HWND {
    HWND(JANELA.load(Ordering::SeqCst) as *mut c_void)
}

fn sgr(p: &[i32]) {
    let pen = &mut a().scr.pen;
    if p.is_empty() {
        *pen = Cell::default();
        return;
    }
    let mut i = 0;
    while i < p.len() {
        let v = p[i];
        match v {
            0 => {
                pen.fg = F_DEFAULT;
                pen.bg = F_DEFAULT;
                pen.attr = 0;
            }
            1 => pen.attr |= A_BOLD,
            2 => pen.attr |= A_DIM,
            3 => pen.attr |= A_ITAL,
            4 => pen.attr |= A_UNDER,
            7 => pen.attr |= A_INV,
            22 => pen.attr &= !(A_BOLD | A_DIM),
            23 => pen.attr &= !A_ITAL,
            24 => pen.attr &= !A_UNDER,
            27 => pen.attr &= !A_INV,
            30..=37 => pen.fg = (v - 30) as u32,
            90..=97 => pen.fg = (v - 90 + 8) as u32,
            39 => pen.fg = F_DEFAULT,
            40..=47 => pen.bg = (v - 40) as u32,
            100..=107 => pen.bg = (v - 100 + 8) as u32,
            49 => pen.bg = F_DEFAULT,
            38 | 48 if i + 1 < p.len() => {
                let mut c = F_DEFAULT;
                if p[i + 1] == 5 && i + 2 < p.len() {
                    c = 0x01000000 | p[i + 2] as u32 & 255; // paleta de 256 (marcada)
                    i += 2;
                } else if p[i + 1] == 2 && i + 4 < p.len() {
                    c = 0x02000000 | ((p[i + 2] as u32 & 255) << 16) | ((p[i + 3] as u32 & 255) << 8) | (p[i + 4] as u32 & 255);
                    i += 4;
                }
                if v == 38 {
                    pen.fg = c;
                } else {
                    pen.bg = c;
                }
            }
            _ => {}
        }
        i += 1;
    }
}
fn csi(fin: u8) {
    let mut p: Vec<i32> = Vec::new();
    {
        let mut cur = -1i32;
        for c in a().ps.params.bytes() {
            if c.is_ascii_digit() {
                cur = cur.max(0).saturating_mul(10).saturating_add((c - b'0') as i32);
            } else if c == b';' || c == b':' {
                p.push(cur.max(0));
                cur = -1;
            }
        }
        if cur >= 0 || !a().ps.params.is_empty() {
            p.push(cur.max(0));
        }
    }
    let pp = |i: usize, def: i32| if i < p.len() && p[i] > 0 { p[i].min(i16::MAX as i32) } else { def };
    let s = &mut a().scr;
    s.pending_wrap = s.pending_wrap && fin == b'm';
    let clamp = |s: &mut Screen| {
        s.cx = s.cx.clamp(0, s.cols - 1);
        s.cy = s.cy.clamp(0, s.rows - 1);
    };
    if a().ps.privc == b'?' {
        let on = fin == b'h';
        if fin != b'h' && fin != b'l' {
            return;
        }
        for &m in &p {
            match m {
                25 => s.cursor_visible = on,
                7 => s.auto_wrap = on,
                1 => s.app_cursor = on,
                2004 => s.bracketed_paste = on,
                1000 | 1002 | 1003 => s.mouse = if on { m as u16 } else { 0 },
                1006 => s.mouse_sgr = on,
                1049 | 1047 | 47 => {
                    if on && !s.use_alt {
                        if m == 1049 {
                            s.saved_x = s.cx;
                            s.saved_y = s.cy;
                        }
                        s.use_alt = true;
                        let c = s.cols as usize;
                        for l in s.alt.iter_mut() {
                            *l = vec![Cell::default(); c];
                        }
                    } else if !on && s.use_alt {
                        s.use_alt = false;
                        if m == 1049 {
                            s.restore_cursor();
                        }
                    }
                }
                _ => {}
            }
        }
        return;
    }
    if a().ps.privc == b'>' || a().ps.privc == b'=' {
        if fin == b'c' {
            a().reply += "\x1b[>0;10;1c";
        }
        return;
    }
    // CSI < u (kitty keyboard pop, sent by Claude Code) would otherwise hit 'u' and restore a stale cursor
    if a().ps.privc != 0 || a().ps.inter {
        return;
    }
    let (cy, cx) = (s.cy as usize, s.cx as usize);
    match fin {
        b'A' => s.cy = (if s.cy >= s.top { s.top } else { 0 }).max(s.cy - pp(0, 1)),
        b'B' | b'e' => s.cy = (if s.cy <= s.bottom { s.bottom } else { s.rows - 1 }).min(s.cy + pp(0, 1)),
        b'C' | b'a' => s.cx = (s.cols - 1).min(s.cx + pp(0, 1)),
        b'D' => s.cx = (s.cx - pp(0, 1)).max(0),
        b'E' => {
            s.cx = 0;
            s.cy = (s.rows - 1).min(s.cy + pp(0, 1));
        }
        b'F' => {
            s.cx = 0;
            s.cy = (s.cy - pp(0, 1)).max(0);
        }
        b'G' | b'`' => {
            s.cx = pp(0, 1) - 1;
            clamp(s);
        }
        b'd' => {
            s.cy = pp(0, 1) - 1;
            clamp(s);
        }
        b'H' | b'f' => {
            s.cy = pp(0, 1) - 1;
            s.cx = pp(1, 1) - 1;
            clamp(s);
        }
        b'J' => s.erase_in_display(p.first().copied().unwrap_or(0)),
        b'K' => s.erase_in_line(p.first().copied().unwrap_or(0)),
        b'X' => {
            let (n, cols, bg) = (pp(0, 1) as usize, s.cols as usize, s.pen.bg);
            let l = &mut s.buf()[cy];
            for i in cx..(cx + n).min(cols) {
                l[i] = Cell { bg, ..Default::default() };
            }
        }
        b'@' => {
            let cols = s.cols as usize;
            let n = (pp(0, 1) as usize).min(cols - cx);
            let l = &mut s.buf()[cy];
            l.copy_within(cx..cols - n, cx + n);
            l[cx..cx + n].fill(Cell::default());
        }
        b'P' => {
            let cols = s.cols as usize;
            let n = (pp(0, 1) as usize).min(cols - cx);
            let l = &mut s.buf()[cy];
            l.drain(cx..cx + n);
            l.resize(cols, Cell::default());
        }
        b'L' | b'M' => {
            if s.cy >= s.top && s.cy <= s.bottom {
                let (b, n) = (s.bottom as usize, pp(0, 1).min(s.bottom - s.cy + 1));
                for _ in 0..n {
                    let blank = s.blank();
                    let buf = s.buf();
                    if fin == b'L' {
                        buf.remove(b);
                        buf.insert(cy, blank);
                    } else {
                        buf.remove(cy);
                        buf.insert(b, blank);
                    }
                }
            }
        }
        b'S' => s.scroll_up(pp(0, 1)),
        b'T' => s.scroll_down(pp(0, 1)),
        b'm' => sgr(&p),
        b'r' => {
            s.top = pp(0, 1) - 1;
            s.bottom = pp(1, s.rows) - 1;
            if s.top >= s.bottom || s.bottom >= s.rows {
                s.top = 0;
                s.bottom = s.rows - 1;
            }
            s.cx = 0;
            s.cy = 0;
        }
        b's' => {
            s.saved_x = s.cx;
            s.saved_y = s.cy;
        }
        b'u' => s.restore_cursor(),
        b'n' => {
            if pp(0, 0) == 6 {
                let r = format!("\x1b[{};{}R", s.cy + 1, s.cx + 1);
                a().reply += &r;
            } else if pp(0, 0) == 5 {
                a().reply += "\x1b[0n";
            }
        }
        b'c' => a().reply += "\x1b[?1;0c",
        _ => {} // t (janela), q (estilo do cursor) e o resto: ignorados
    }
}
fn osc() {
    let o = String::from_utf8_lossy(&a().ps.osc).to_string();
    let (num, arg) = o.split_once(';').unwrap_or((&o, ""));
    if num == "0" || num == "2" {
        a().scr.title = arg.to_string();
    } else if let Some(path) = arg.strip_prefix("9;").filter(|_| num == "9") {
        // pasta atual (marca do prompt)
        let path = path.strip_prefix('"').and_then(|p| p.strip_suffix('"')).unwrap_or(path);
        a().scr.cwd = path.to_string();
    }
}
fn feed(data: &[u8]) {
    let mut i = 0;
    while i < data.len() {
        let c = data[i];
        let ps = &mut a().ps;
        match ps.st {
            St::Ground => {
                let s = &mut a().scr;
                if c == 0x1B {
                    ps.st = St::Esc;
                } else if c < 0x20 || c == 0x7F {
                    match c {
                        b'\r' => {
                            s.cx = 0;
                            s.pending_wrap = false;
                        }
                        b'\n' | 0x0B | 0x0C => {
                            s.line_feed();
                            s.pending_wrap = false;
                        }
                        0x08 => {
                            if s.cx > 0 {
                                s.cx -= 1;
                            }
                            s.pending_wrap = false;
                        }
                        b'\t' => s.cx = (s.cols - 1).min((s.cx / 8 + 1) * 8),
                        _ => {}
                    }
                } else if ps.need > 0 {
                    // UTF-8
                    ps.utf8.push(c);
                    ps.need -= 1;
                    if ps.need == 0 {
                        if let Some(ch) = std::str::from_utf8(&ps.utf8).ok().and_then(|t| t.chars().next()) {
                            s.put(ch);
                        }
                    }
                } else if c >= 0xC0 {
                    ps.utf8 = vec![c];
                    ps.need = if c >= 0xF0 {
                        3
                    } else if c >= 0xE0 {
                        2
                    } else {
                        1
                    };
                } else if c < 0x80 {
                    s.put(c as char);
                }
            }
            St::Esc => {
                ps.st = St::Ground;
                let s = &mut a().scr;
                match c {
                    b'[' => {
                        ps.st = St::Csi;
                        ps.params.clear();
                        ps.privc = 0;
                        ps.inter = false;
                    }
                    b']' => {
                        ps.st = St::Osc;
                        ps.osc.clear();
                    }
                    b'(' | b')' => ps.st = St::Charset,
                    b'7' => {
                        s.saved_x = s.cx;
                        s.saved_y = s.cy;
                    }
                    b'8' => {
                        s.restore_cursor();
                    }
                    b'M' => {
                        if s.cy == s.top {
                            s.scroll_down(1);
                        } else if s.cy > 0 {
                            s.cy -= 1;
                        }
                    }
                    b'D' => s.line_feed(),
                    b'E' => {
                        s.cx = 0;
                        s.line_feed();
                    }
                    b'c' => {
                        let (c_, r_) = (s.cols, s.rows);
                        s.init(c_, r_);
                        s.pen = Cell::default();
                    }
                    _ => {}
                }
            }
            St::Charset => ps.st = St::Ground,
            St::Csi => {
                if (0x40..=0x7E).contains(&c) {
                    ps.st = St::Ground;
                    csi(c);
                } else if matches!(c, b'?' | b'>' | b'=' | b'<') {
                    ps.privc = c;
                } else if (0x20..=0x2F).contains(&c) {
                    ps.inter = true;
                } else {
                    if ps.params.len() >= 1024 {
                        ps.params.clear();
                        ps.st = St::IgnoreCsi;
                    } else {
                        ps.params.push(c as char);
                    }
                }
            }
            St::IgnoreCsi => {
                if (0x40..=0x7e).contains(&c) {
                    ps.st = St::Ground;
                } else if c == 0x1b {
                    ps.st = St::Esc;
                }
            }
            St::Osc => {
                if c == 0x07 {
                    osc();
                    a().ps.st = St::Ground;
                } else if c == 0x1B {
                    ps.st = St::OscEsc;
                } else if ps.osc.len() < 4096 {
                    ps.osc.push(c);
                }
            }
            St::OscEsc => {
                osc();
                if c == b'\\' {
                    a().ps.st = St::Ground;
                } else {
                    a().ps.st = St::Esc;
                    continue; // o mesmo byte de novo, agora no estado ESC
                }
            }
        }
        i += 1;
    }
}

// ---------------------------------------------------------------------------
// pseudoconsole (ConPTY) e o shell
// Bound bytes held by both the queue and a blocked writer. A paste either
// fits in full or is rejected before copying it into the channel.
const INPUT_LIMIT: usize = 8 * 1024 * 1024;
static QUEUED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
struct PendingInput(Vec<u8>);
impl PendingInput {
    fn reserve(bytes: &[u8]) -> Option<Self> {
        QUEUED.try_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
            used.checked_add(bytes.len()).filter(|&total| total <= INPUT_LIMIT)
        }).ok()?;
        Some(Self(bytes.to_vec()))
    }
}
impl Drop for PendingInput {
    fn drop(&mut self) {
        QUEUED.fetch_sub(self.0.len(), Ordering::Relaxed);
    }
}

#[cfg(test)]
mod stability_tests {
    use super::*;

    #[test]
    fn saturated_output_yields_and_preserves_every_byte() {
        let (tx, rx) = sync_channel(OUTPUT_SLOTS);
        let data: Vec<_> = (0..OUTPUT_CHUNK * OUTPUT_SLOTS).map(|i| (i % 251) as u8).collect();
        for chunk in data.chunks(OUTPUT_CHUNK) { tx.try_send(chunk.to_vec()).unwrap(); }
        assert!(tx.try_send(vec![0]).is_err());
        let mut pump = OutputPump::new(rx);
        let mut received = Vec::new();
        assert!(pump.drain(|s| received.extend_from_slice(s), || true));
        assert_eq!(received.len(), OUTPUT_SLICE);
        let mut turns = 1;
        while pump.drain(|s| received.extend_from_slice(s), || false) { turns += 1; }
        assert!(turns >= 16);
        assert_eq!(received, data);
        drop(pump);
        assert!(tx.try_send(vec![0]).is_err());
    }

    #[test]
    fn restored_cursor_remains_inside_resized_buffer() {
        let mut screen = Screen::default();
        screen.init(80, 24);
        screen.saved_x = 79;
        screen.saved_y = 23;
        screen.resize(10, 4);
        screen.restore_cursor();
        assert_eq!((screen.cx, screen.cy), (9, 3));
        screen.put('x');
    }

    #[test]
    fn huge_scroll_is_limited_to_the_visible_region() {
        let mut screen = Screen::default();
        screen.init(10, 4);
        screen.scroll_up(i32::MAX);
        assert_eq!(screen.history.len(), 4);
        screen.scroll_down(i32::MAX);
        assert_eq!(screen.main.len(), 4);
    }

    static INPUT_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn stalled_pipe_does_not_block_enqueue_or_leak_budget() {
        let _guard = INPUT_TEST.lock().unwrap();
        let mut read = HANDLE::default();
        let mut write = HANDLE::default();
        unsafe { CreatePipe(&mut read, &mut write, None, 4096).unwrap(); }
        let wr = write.0 as isize;
        let (tx, rx) = sync_channel(1);
        assert!(enqueue_input(&tx, &vec![1; 1024 * 1024]));
        let writer = std::thread::spawn(move || write_input(wr, rx));
        let (done, result) = sync_channel(1);
        let producer = std::thread::spawn(move || {
            // The first write exceeds the unread pipe. Wait for its queue slot.
            let start = std::time::Instant::now();
            while !enqueue_input(&tx, b"second") {
                if start.elapsed().as_secs() >= 4 { return; }
                std::thread::yield_now();
            }
            let _ = done.send(enqueue_input(&tx, b"third"));
        });
        let rejected = result.recv_timeout(std::time::Duration::from_secs(5));
        unsafe { CloseHandle(read).unwrap(); }
        writer.join().unwrap();
        assert_eq!(rejected, Ok(false));
        producer.join().unwrap();
        assert_eq!(QUEUED.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn input_budget_is_released_after_rejection_and_disconnect() {
        let _guard = INPUT_TEST.lock().unwrap();
        let (tx, rx) = sync_channel(1);
        assert!(tx.try_send(PendingInput::reserve(b"ok").unwrap()).is_ok());
        assert!(tx.try_send(PendingInput::reserve(b"full").unwrap()).is_err());
        assert_eq!(QUEUED.load(Ordering::Relaxed), 2);
        assert!(PendingInput::reserve(&vec![0; INPUT_LIMIT]).is_none());
        drop(rx);
        assert_eq!(QUEUED.load(Ordering::Relaxed), 0);
    }
}

fn write_input(wr: isize, writes: Receiver<PendingInput>) {
    unsafe {
        let pipe = HANDLE(wr as *mut c_void);
        'writer: for bytes in writes {
            let mut pending = bytes.0.as_slice();
            while !pending.is_empty() {
                let mut written = 0;
                if WriteFile(pipe, Some(pending), Some(&mut written), None).is_err() || written == 0 {
                    break 'writer;
                }
                pending = &pending[written as usize..];
            }
        }
        let _ = CloseHandle(pipe);
    }
}

fn enqueue_input(tx: &SyncSender<PendingInput>, bytes: &[u8]) -> bool {
    bytes.is_empty() || PendingInput::reserve(bytes).is_some_and(|input| tx.try_send(input).is_ok())
}

fn send(s: &[u8]) {
    if let Some(tx) = &a().input {
        if !enqueue_input(tx, s) {
            // The shell stopped accepting input. Never block the window procedure on its pipe.
            unsafe { let _ = FlashWindow(a().hwnd, true); }
        }
    }
}
unsafe fn notify_terminal(message: u32) -> bool {
    loop {
        let hwnd = janela();
        if hwnd.0.is_null() || !IsWindow(hwnd).as_bool() {
            return false;
        }
        if PostMessageW(hwnd, message, WPARAM(0), LPARAM(0)).is_ok() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn start_shell(start_dir: &str, cols: i32, rows: i32) -> bool {
    unsafe {
        let (mut in_read, mut in_write, mut out_read, mut out_write) = (HANDLE::default(), HANDLE::default(), HANDLE::default(), HANDLE::default());
        if CreatePipe(&mut in_read, &mut in_write, None, 0).is_err() || CreatePipe(&mut out_read, &mut out_write, None, 0).is_err() {
            return false;
        }
        let Ok(hpc) = CreatePseudoConsole(COORD { X: cols as i16, Y: rows as i16 }, in_read, out_write, 0) else { return false };
        let _ = CloseHandle(in_read);
        let _ = CloseHandle(out_write);
        a().pc = hpc;
        // The writer thread owns the pipe after successful startup.
        let mut sz = 0usize;
        let _ = InitializeProcThreadAttributeList(LPPROC_THREAD_ATTRIBUTE_LIST::default(), 1, 0, &mut sz);
        let mut attrs = vec![0u8; sz];
        let lst = LPPROC_THREAD_ATTRIBUTE_LIST(attrs.as_mut_ptr() as *mut c_void);
        let _ = InitializeProcThreadAttributeList(lst, 1, 0, &mut sz);
        let _ = UpdateProcThreadAttribute(lst, 0, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize, Some(hpc.0 as *const c_void), std::mem::size_of::<HPCON>(), None, None);
        // STARTF_USESTDHANDLES com nada: se este processo tiver a saída redirecionada (aberto de um script), o filho
        // herdaria esses canais em vez do pseudoconsole
        let si = STARTUPINFOEXW { StartupInfo: STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOEXW>() as u32, dwFlags: STARTF_USESTDHANDLES, ..Default::default() }, lpAttributeList: lst };
        // a marca da pasta atual (OSC 9;9) entra antes do prompt de sempre; o prompt do usuário continua igual
        let mut env: Vec<u16> = Vec::new();
        let cmd = if a().is_cmd {
            a().shell_name = "cmd".into();
            // ambiente do pai + PROMPT com a marca
            let e = GetEnvironmentStringsW();
            let mut p = e.0;
            while *p != 0 {
                let mut n = 0;
                while *p.add(n) != 0 {
                    n += 1;
                }
                let s = std::slice::from_raw_parts(p, n + 1);
                if !from_w(&s[..n]).to_uppercase().starts_with("PROMPT=") {
                    env.extend_from_slice(s);
                }
                p = p.add(n + 1);
            }
            let _ = FreeEnvironmentStringsW(e);
            env.extend(w("PROMPT=$E]9;9;$P$E\\$P$G"));
            env.extend([0, 0]);
            "cmd.exe".to_string()
        } else {
            a().shell_name = "powershell".into();
            let mut c = "powershell.exe -NoLogo -NoExit -Command \"$__p = $function:prompt; function global:prompt { $l = $executionContext.SessionState.Path.CurrentLocation; [char]27 + ']9;9;' + $l.ProviderPath + [char]27 + '\\' + (& $__p) }".to_string();
            if !a().run.is_empty() {
                // roda o script como o "Executar com o PowerShell" do Windows, mas aqui dentro
                c += &format!("; Set-ExecutionPolicy -Scope Process Bypass -Force; & '{}'", a().run.replace('\'', "''"));
            }
            c + "\""
        };
        let mut cmdw = wz(&cmd);
        let dir = wz(start_dir);
        let mut pi = PROCESS_INFORMATION::default();
        let flags = EXTENDED_STARTUPINFO_PRESENT | if env.is_empty() { PROCESS_CREATION_FLAGS(0) } else { CREATE_UNICODE_ENVIRONMENT };
        let ok = CreateProcessW(
            None,
            PWSTR(cmdw.as_mut_ptr()),
            None,
            None,
            FALSE,
            flags,
            if env.is_empty() { None } else { Some(env.as_ptr() as *const c_void) },
            if start_dir.is_empty() { PCWSTR::null() } else { pc(&dir) },
            &si.StartupInfo,
            &mut pi,
        );
        DeleteProcThreadAttributeList(lst);
        if ok.is_err() {
            return false;
        }
        let child = std::sync::Arc::new(ChildHandle(pi.hProcess.0 as isize));
        a().proc_ = Some(child.clone());
        let _ = CloseHandle(pi.hThread);
        // leitura da saída: junta tudo num buffer e avisa a janela (uma mensagem por vez)
        let (input, writes) = sync_channel::<PendingInput>(256);
        a().input = Some(input);
        let wr = in_write.0 as isize;
        std::thread::spawn(move || write_input(wr, writes));
        let (tx, output) = sync_channel(OUTPUT_SLOTS);
        a().output = Some(OutputPump::new(output));
        let rd = out_read.0 as isize;
        std::thread::spawn(move || {
            let h = HANDLE(rd as *mut c_void);
            let mut buf = vec![0u8; OUTPUT_CHUNK];
            loop {
                let mut n = 0u32;
                if ReadFile(h, Some(&mut buf), Some(&mut n), None).is_err() || n == 0 {
                    break;
                }
                if tx.send(buf[..n as usize].to_vec()).is_err() {
                    break;
                }
                if !notify_terminal(WM_TERM_OUTPUT) {
                    break;
                }
            }
            let _ = CloseHandle(h);
        });
        std::thread::spawn(move || {
            WaitForSingleObject(HANDLE(child.0 as *mut c_void), INFINITE);
            drop(child);
            let _ = notify_terminal(WM_TERM_EXIT);
        });
        true
    }
}

/// os programas abertos pelo shell desta janela, pelo nome (o conhost é do próprio Windows)
fn em_execucao() -> Vec<String> {
    use comum::windows::Win32::System::Diagnostics::ToolHelp::*;
    let mut v = Vec::new();
    unsafe {
        let Some(c) = a().proc_.as_ref() else { return v };
        let shell = GetProcessId(HANDLE(c.0 as *mut c_void));
        if shell == 0 {
            return v;
        }
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return v };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut tem = Process32FirstW(snap, &mut e).is_ok();
        while tem {
            if e.th32ParentProcessID == shell {
                let n = from_w(&e.szExeFile);
                if !n.eq_ignore_ascii_case("conhost.exe") {
                    let nome = if n.to_ascii_lowercase().ends_with(".exe") { &n[..n.len() - 4] } else { &n };
                    v.push(nome.to_string());
                }
            }
            tem = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    v
}
/// como o Terminal do Mac: só com o shell parado fecha direto; com outro programa rodando, pergunta antes
fn pode_fechar() -> bool {
    static PERGUNTANDO: AtomicBool = AtomicBool::new(false);
    let progs = em_execucao();
    if progs.is_empty() {
        return true;
    }
    if PERGUNTANDO.swap(true, Ordering::SeqCst) {
        return false;
    }
    let msg = format!("{}\n\n{} {}", tr("Deseja encerrar os processos em execução nesta janela?"), tr("Fechar esta janela encerrará os processos em execução:"), progs.join(", "));
    let r = message_box(&msg, "Terminal", MB_OKCANCEL | MB_ICONWARNING);
    PERGUNTANDO.store(false, Ordering::SeqCst);
    r == IDOK
}

// ---------------------------------------------------------------------------
// janela e desenho
fn scale() -> f32 {
    if a().foto.is_some() {
        2.0
    } else {
        unsafe { GetDpiForWindow(a().hwnd) as f32 / 96.0 }
    }
}
fn client() -> (f32, f32) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(a().hwnd, &mut r);
    }
    if a().foto.is_some() {
        return (r.right as f32 / unsafe { GetDpiForWindow(a().hwnd) as f32 / 96.0 }, r.bottom as f32 / unsafe { GetDpiForWindow(a().hwnd) as f32 / 96.0 });
    }
    let s = scale();
    (r.right as f32 / s, r.bottom as f32 / s)
}
fn hexc(v: u32, al: f32) -> Cor {
    rgb(((v >> 16) & 255) as i32, ((v >> 8) & 255) as i32, (v & 255) as i32, al)
}
fn palette256(i: u32) -> u32 {
    if i < 16 {
        return ANSI[i as usize];
    }
    if i < 232 {
        let i = i - 16;
        let f = |x: u32| if x > 0 { 55 + x * 40 } else { 0 };
        return (f(i / 36) << 16) | (f((i / 6) % 6) << 8) | f(i % 6);
    }
    let v = 8 + (i - 232) * 10;
    (v << 16) | (v << 8) | v
}
fn resolve(c: u32, fg: bool) -> u32 {
    if c == F_DEFAULT {
        return if fg { DEF_FG } else { DEF_BG };
    }
    match c & 0xFF000000 {
        0x02000000 => c & 0xFFFFFF,
        0x01000000 => palette256(c & 255),
        _ => ANSI[(c & 15) as usize],
    }
}
fn cols_for(wd: f32) -> i32 {
    20.max(((wd - 2.0 * PAD_X - 6.0) / a().cw) as i32)
}
fn rows_for(h: f32) -> i32 {
    5.max(((h - TITLE_H - 2.0 * PAD_Y) / a().ch) as i32)
}
fn title_text() -> String {
    let mut dir = a().scr.cwd.clone();
    while dir.chars().count() > 3 && (dir.ends_with('\\') || dir.ends_with('/')) {
        dir.pop();
    }
    let name = if dir.is_empty() {
        String::new()
    } else if dir.chars().count() <= 3 {
        dir.clone()
    } else {
        dir.rsplit(['\\', '/']).next().unwrap_or("").to_string()
    };
    format!("{}{} — {}×{}", if name.is_empty() { String::new() } else { name + " — " }, a().shell_name, a().scr.cols, a().scr.rows)
}
fn hist_count() -> i32 {
    if a().scr.use_alt {
        0
    } else {
        a().scr.history.len() as i32
    }
}
/// linha absoluta (histórico + tela atual)
fn line_at(abs: i32) -> Option<&'static Line> {
    let h = hist_count();
    let s = &a().scr;
    if abs < 0 {
        return None;
    }
    if abs < h {
        return s.history.get(abs as usize);
    }
    let r = abs - h;
    let b = if s.use_alt { &s.alt } else { &s.main };
    if r < s.rows {
        b.get(r as usize)
    } else {
        None
    }
}
fn selected(row: i32, c: i32) -> bool {
    if !a().has_sel {
        return false;
    }
    let (mut p, mut q) = (a().sel_a, a().sel_b);
    if p.y > q.y || (p.y == q.y && p.x > q.x) {
        std::mem::swap(&mut p, &mut q);
    }
    !(row < p.y || row > q.y || (row == p.y && c < p.x) || (row == q.y && c >= q.x))
}
fn fg_of(d: &Cell) -> u32 {
    let mut f = if d.attr & A_INV != 0 { resolve(d.bg, false) } else { resolve(d.fg, true) };
    if d.attr & A_BOLD != 0 && d.fg != F_DEFAULT && d.fg & 0xFF000000 == 0 && d.fg < 8 {
        f = ANSI[(d.fg + 8) as usize]; // negrito clareia, como no Mac
    }
    f
}
fn bg_of(d: &Cell) -> u32 {
    if d.attr & A_INV != 0 {
        resolve(d.fg, true)
    } else {
        resolve(d.bg, false)
    }
}
/// Prompt icons (oh-my-posh, starship...) live in the Private Use Area, which only Nerd Fonts cover.
fn reserva_nerd() -> Option<IDWriteFontFallback> {
    unsafe {
        let mut col: Option<IDWriteFontCollection> = None;
        dw().GetSystemFontCollection(&mut col, false).ok()?;
        let col = col?;
        let mut melhor = (0, String::new());
        for i in 0..col.GetFontFamilyCount() {
            let Ok(nomes) = col.GetFontFamily(i).and_then(|f| f.GetFamilyNames()) else { continue };
            let mut buf = vec![0u16; nomes.GetStringLength(0).unwrap_or(0) as usize + 1];
            if nomes.GetString(0, &mut buf).is_err() {
                continue;
            }
            let nome = String::from_utf16_lossy(&buf[..buf.len() - 1]);
            let nota = if nome.contains("Symbols Nerd Font Mono") {
                4
            } else if nome.contains("Symbols Nerd Font") {
                3
            } else if nome.contains("Nerd Font Mono") || nome.ends_with(" NFM") {
                2
            } else if nome.contains("Nerd Font") || nome.ends_with(" NF") {
                1
            } else {
                0
            };
            if nota > melhor.0 {
                melhor = (nota, nome);
            }
        }
        if melhor.0 == 0 {
            return None;
        }
        let b = dw().cast::<IDWriteFactory2>().ok()?.CreateFontFallbackBuilder().ok()?;
        let fam = wz(&melhor.1);
        let pua = [DWRITE_UNICODE_RANGE { first: 0xE000, last: 0xF8FF }, DWRITE_UNICODE_RANGE { first: 0xF0000, last: 0xFFFFD }];
        let _ = b.AddMapping(&pua, &[fam.as_ptr()], None, PCWSTR::null(), PCWSTR::null(), 1.0);
        if let Some(base) = cjk::reserva(dw()) {
            let _ = b.AddMappings(&base);
        }
        b.CreateFontFallback().ok()
    }
}

/// Block elements U+2580..259F drawn as rectangles: the fonts lack the quadrants of the Claude Code mascot, and the
/// fallback font drew them at another size.
unsafe fn bloco(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, ch: u32, l: f32, t: f32, r: f32, b: f32) {
    let sc = scale();
    let snap = |v: f32| (v * sc).round() / sc;
    let (l, t, r, b) = (snap(l), snap(t), snap(r), snap(b));
    let (w, h) = (r - l, b - t);
    let (mx, my) = (snap(l + w / 2.0), snap(t + h / 2.0));
    let fill = |x1: f32, y1: f32, x2: f32, y2: f32| rt.FillRectangle(&rf(x1, y1, x2, y2), br);
    rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
    match ch {
        0x2580 => fill(l, t, r, my),
        0x2581..=0x2588 => fill(l, snap(b - h * (ch - 0x2580) as f32 / 8.0), r, b), // ▁..█
        0x2589..=0x258F => fill(l, t, snap(l + w * (0x2590 - ch) as f32 / 8.0), b), // ▉..▏
        0x2590 => fill(mx, t, r, b),
        0x2591..=0x2593 => {
            // ░▒▓
            let c = br.GetColor();
            br.SetColor(&D2D1_COLOR_F { a: c.a * (ch - 0x2590) as f32 / 4.0, ..c });
            fill(l, t, r, b);
            br.SetColor(&c);
        }
        0x2594 => fill(l, t, r, snap(t + h / 8.0)),
        0x2595 => fill(snap(r - w / 8.0), t, r, b),
        _ => {
            // quadrants ▖..▟: 1 top left, 2 top right, 4 bottom left, 8 bottom right
            let m = [4u8, 8, 1, 13, 9, 7, 11, 2, 6, 14][(ch - 0x2596) as usize];
            if m & 1 != 0 {
                fill(l, t, mx, my);
            }
            if m & 2 != 0 {
                fill(mx, t, r, my);
            }
            if m & 4 != 0 {
                fill(l, my, mx, b);
            }
            if m & 8 != 0 {
                fill(mx, my, r, b);
            }
        }
    }
    rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
}
fn ln(rt: &ID2D1RenderTarget, b: &ID2D1SolidColorBrush, x1: f32, y1: f32, x2: f32, y2: f32, wd: f32) {
    unsafe { rt.DrawLine(pt(x1, y1), pt(x2, y2), b, wd, None) }
}
fn push_char(s: &mut Vec<u16>, ch: char) {
    let mut b = [0u16; 2];
    s.extend_from_slice(ch.encode_utf16(&mut b));
}
unsafe fn render_into(rt: &ID2D1RenderTarget) {
    let (sw, sh) = client();
    rt.Clear(Some(&hexc(DEF_BG, 1.0)));
    let Ok(br) = rt.CreateSolidColorBrush(&hexc(DEF_FG, 1.0), None) else { return };
    let (cw, chh, base) = (a().cw, a().ch, a().base);
    // ---- texto
    let hist = hist_count();
    let first = hist - a().view;
    let (x0, y0) = (PAD_X, TITLE_H + PAD_Y);
    rt.PushAxisAlignedClip(&rf(0.0, TITLE_H, sw, sh), D2D1_ANTIALIAS_MODE_ALIASED);
    let (rows, cols) = (a().scr.rows, a().scr.cols);
    for r in 0..rows {
        let Some(l) = line_at(first + r) else { continue };
        let y = y0 + r as f32 * chh;
        let n = (l.len() as i32).min(cols) as usize;
        // fundos (corridas da mesma cor) e seleção
        let mut c = 0;
        while c < n {
            let sel = selected(first + r, c as i32);
            let bg = bg_of(&l[c]);
            let mut e = c + 1;
            while e < n && bg_of(&l[e]) == bg && selected(first + r, e as i32) == sel {
                e += 1;
            }
            let q = rf(x0 + c as f32 * cw, y, x0 + e as f32 * cw, y + chh);
            if sel {
                br.SetColor(&if a().active { col(0.30, 0.45, 0.75, 0.85) } else { col(1.0, 1.0, 1.0, 0.20) });
                rt.FillRectangle(&q, &br);
            } else if bg != DEF_BG {
                br.SetColor(&hexc(bg, 1.0));
                rt.FillRectangle(&q, &br);
            }
            c = e;
        }
        // texto (corridas com os mesmos atributos)
        let mut c = 0;
        while c < n {
            if l[c].attr & A_WIDE2 != 0 {
                c += 1;
                continue;
            }
            let fg = fg_of(&l[c]);
            let at = l[c].attr & (A_BOLD | A_UNDER | A_DIM | A_ITAL);
            let mut run: Vec<u16> = Vec::new();
            let mut e = c;
            while e < n {
                let d = &l[e];
                if d.attr & A_WIDE2 != 0 {
                    e += 1;
                    continue;
                }
                if fg_of(d) != fg || d.attr & (A_BOLD | A_UNDER | A_DIM | A_ITAL) != at {
                    break;
                }
                // non-ASCII glyphs often come from a fallback font with another advance: draw each in its own cell
                let so = !d.ch.is_ascii();
                if so && e > c {
                    break;
                }
                push_char(&mut run, d.ch);
                e += 1;
                if so {
                    break;
                }
            }
            let ch0 = l[c].ch as u32;
            if (0x2580..=0x259F).contains(&ch0) {
                br.SetColor(&hexc(fg, if at & A_DIM != 0 { 0.6 } else { 1.0 }));
                bloco(rt, &br, ch0, x0 + c as f32 * cw, y, x0 + (c + 1) as f32 * cw, y + chh);
            } else if run.iter().any(|&u| u != b' ' as u16) {
                br.SetColor(&hexc(fg, if at & A_DIM != 0 { 0.6 } else { 1.0 }));
                let tf = if at & A_BOLD != 0 { &a().tf_mono_b } else { &a().tf_mono };
                rt.DrawText(&run, tf, &rf(x0 + c as f32 * cw, y, x0 + (e + 2) as f32 * cw, y + chh), &br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
            }
            if at & A_UNDER != 0 {
                br.SetColor(&hexc(fg, 1.0));
                ln(rt, &br, x0 + c as f32 * cw, y + base + 1.5, x0 + e as f32 * cw, y + base + 1.5, 1.0);
            }
            c = e.max(c + 1);
        }
    }
    // cursor: bloco cinza (vazado quando a janela não está ativa), só na tela de baixo
    if a().scr.cursor_visible && a().view == 0 {
        let (cx, cy) = (x0 + a().scr.cx as f32 * cw, y0 + a().scr.cy as f32 * chh);
        let cr = rf(cx, cy, cx + cw, cy + chh);
        br.SetColor(&col(0.62, 0.62, 0.62, 1.0));
        if a().active {
            rt.FillRectangle(&cr, &br);
            // a letra embaixo do cursor fica escura
            if let Some(l) = line_at(hist + a().scr.cy) {
                if let Some(cell) = l.get(a().scr.cx as usize) {
                    if cell.ch != ' ' {
                        let mut t = Vec::new();
                        push_char(&mut t, cell.ch);
                        br.SetColor(&hexc(DEF_BG, 1.0));
                        rt.DrawText(&t, &a().tf_mono, &rf(cx, cy, cx + cw * 2.0, cy + chh), &br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                    }
                }
            }
        } else {
            rt.DrawRectangle(&rf(cr.left + 0.5, cr.top + 0.5, cr.right - 0.5, cr.bottom - 0.5), &br, 1.0, None);
        }
    }
    // barra de rolagem fina enquanto olha o histórico
    if a().view > 0 && hist > 0 {
        let h = sh - TITLE_H;
        let total = (hist + rows) as f32;
        let th = (h * rows as f32 / total).max(24.0);
        let ty = TITLE_H + (h - th) * (1.0 - a().view as f32 / hist as f32);
        br.SetColor(&col(1.0, 1.0, 1.0, 0.35));
        rt.FillRoundedRectangle(&rr(rf(sw - 9.0, ty + 2.0, sw - 3.0, ty + th - 2.0), 3.0, 3.0), &br);
    }
    rt.PopAxisAlignedClip();

    // ---- barra de título do Mac
    let active = a().active;
    br.SetColor(&if active { col(0.22, 0.22, 0.23, 1.0) } else { col(0.17, 0.17, 0.175, 1.0) });
    rt.FillRectangle(&rf(0.0, 0.0, sw, TITLE_H), &br);
    br.SetColor(&col(0.0, 0.0, 0.0, 0.55));
    ln(rt, &br, 0.0, TITLE_H - 0.5, sw, TITLE_H - 0.5, 1.0);
    let fill = semaforo::pick([col(1.0, 0.373, 0.345, 1.0), col(0.996, 0.737, 0.180, 1.0), col(0.157, 0.784, 0.251, 1.0)], semaforo::Kind::Fill);
    let ring = semaforo::pick([col(0.886, 0.275, 0.247, 1.0), col(0.882, 0.631, 0.086, 1.0), col(0.071, 0.675, 0.157, 1.0)], semaforo::Kind::Ring);
    let glyph = semaforo::pick([col(0.302, 0.0, 0.0, 1.0), col(0.6, 0.341, 0.0, 1.0), col(0.0, 0.396, 0.0, 1.0)], semaforo::Kind::Glyph);
    let lit = active || a().hover_lights;
    for k in 0..3 {
        // padrão do projeto: 14 pt, 23 entre centros; barra fina: o primeiro em 19
        // semaforos_direita=1: os três botões vão para o canto direito, como os da DLL
        let c = pt(semaforo::luz_x(k as i32, sw, 19.0, 23.0), TITLE_H / 2.0);
        // "Apple Liquid Glass" (experimental): the button stretches when pulled
        let _puxa = comum::elastico::puxar(rt, a().hwnd, k as i32, c, 7.0);
        br.SetColor(&if lit { fill[k] } else { col(0.30, 0.30, 0.31, 1.0) });
        rt.FillEllipse(&ell(c, 7.0, 7.0), &br);
        semaforo::gloss(rt, c, 7.0, &br);
        br.SetColor(&if lit { ring[k] } else { col(0.0, 0.0, 0.0, 0.3) });
        rt.DrawEllipse(&ell(c, 6.75, 6.75), &br, 0.5, None);
        if !a().hover_lights {
            continue;
        }
        br.SetColor(&glyph[k]);
        match k {
            0 => {
                ln(rt, &br, c.x - 2.5, c.y - 2.5, c.x + 2.5, c.y + 2.5, 1.1);
                ln(rt, &br, c.x - 2.5, c.y + 2.5, c.x + 2.5, c.y - 2.5, 1.1);
            }
            1 => ln(rt, &br, c.x - 3.3, c.y, c.x + 3.3, c.y, 1.2),
            _ => {
                ln(rt, &br, c.x - 3.0, c.y, c.x + 3.0, c.y, 1.2);
                ln(rt, &br, c.x, c.y - 3.0, c.x, c.y + 3.0, 1.2);
            }
        }
    }
    // título centrado com a pastinha azul antes
    let t = title_text();
    let mut tw = 0.0;
    if let Ok(tl) = dw().CreateTextLayout(&w(&t), &a().tf_title, 4000.0, TITLE_H) {
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = tl.GetMetrics(&mut m);
        tw = m.widthIncludingTrailingWhitespace;
    }
    let folder = !a().scr.cwd.is_empty();
    let total = tw + if folder { 22.0 } else { 0.0 };
    // a faixa dos três botões à esquerda (72) e 12 de margem; com semaforos_direita=1 a esquerda fica livre
    let mut tx = ((sw - total) / 2.0).max(if semaforo::direita() { 12.0 } else { 84.0 });
    if folder {
        // pasta do Finder em miniatura
        let (fx, fy) = (tx, TITLE_H / 2.0 - 7.0);
        br.SetColor(&col(0.20, 0.56, 0.90, 1.0));
        rt.FillRoundedRectangle(&rr(rf(fx, fy, fx + 7.0, fy + 4.0), 1.2, 1.2), &br);
        br.SetColor(&col(0.33, 0.69, 0.97, 1.0));
        rt.FillRoundedRectangle(&rr(rf(fx, fy + 2.2, fx + 16.0, fy + 13.5), 1.8, 1.8), &br);
        br.SetColor(&col(0.18, 0.48, 0.80, 1.0));
        rt.DrawEllipse(&ell(pt(fx + 8.0, fy + 8.2), 2.4, 2.4), &br, 1.0, None);
        tx += 22.0;
    }
    br.SetColor(&col(1.0, 1.0, 1.0, if active { 0.72 } else { 0.40 }));
    rt.DrawText(&w(&t), &a().tf_title, &rf(tx, 0.0, sw - 10.0, TITLE_H), &br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
}
fn render() {
    unsafe {
        let h = a().hwnd;
        if a().rt.is_none() {
            let mut rc = RECT::default();
            let _ = GetClientRect(h, &mut rc);
            let dpi = GetDpiForWindow(h) as f32;
            let props = D2D1_RENDER_TARGET_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE }, dpiX: dpi, dpiY: dpi, ..Default::default() };
            let hp = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd: h, pixelSize: D2D_SIZE_U { width: rc.right as u32, height: rc.bottom as u32 }, presentOptions: D2D1_PRESENT_OPTIONS_NONE };
            let Ok(r) = d2d().CreateHwndRenderTarget(&props, &hp) else { return };
            r.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            a().rt = r.cast().ok();
            a().hrt = Some(r);
        }
        let Some(rt) = a().rt.clone() else { return };
        rt.BeginDraw();
        render_into(&rt);
        if cantos_win10() > 0 {
            let (sw, sh) = client();
            if let Ok(br) = rt.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0), None) {
                comum::tahoe::sequoia_rim(&rt, &br, sw, sh, 10.0, true);
            }
        }
        if let Err(e) = rt.EndDraw(None, None) {
            if e.code() == D2DERR_RECREATE_TARGET {
                a().rt = None;
                a().hrt = None;
            }
        }
        if !a().shown {
            a().shown = true;
            ampliacao::revelar(h); // abrir animado (o Shell mostra no fim) ou já
            if !comum::squircle::win11() && a().foto.is_none() {
                let mut sh = comum::tahoe::Shadow::create(h);
                sh.set_radius(10.0);
                *SOMBRA.get() = Some(sh);
                sombra_update();
            }
        }
    }
}
fn invalidate() {
    unsafe {
        let _ = InvalidateRect(a().hwnd, None, FALSE);
    }
}
fn set_title() {
    let t = wz(&title_text());
    unsafe {
        let _ = SetWindowTextW(a().hwnd, pc(&t));
    }
}
fn apply_size() {
    let (wd, h) = client();
    let (c, r) = (cols_for(wd), rows_for(h));
    if c == a().scr.cols && r == a().scr.rows {
        return;
    }
    a().scr.resize(c, r);
    if !a().pc.is_invalid() {
        unsafe {
            let _ = ResizePseudoConsole(a().pc, COORD { X: c as i16, Y: r as i16 });
        }
    }
    set_title();
}

// ---- seleção, copiar e colar
fn cell_at(px: i32, py: i32) -> POINT {
    let s = scale();
    let (x, y) = (px as f32 / s - PAD_X, py as f32 / s - TITLE_H - PAD_Y);
    let c = ((x / a().cw).round() as i32).clamp(0, a().scr.cols);
    let r = ((y / a().ch).floor() as i32).clamp(0, a().scr.rows - 1);
    POINT { x: c, y: hist_count() - a().view + r }
}
/// Mouse reporting (DECSET 1000/1002/1003). Shift bypasses it to select text, as in Terminal.app.
unsafe fn mouse_report(button: u8, px: i32, py: i32, press: bool) -> bool {
    if a().scr.mouse == 0 || GetKeyState(VK_SHIFT.0 as i32) < 0 {
        return false;
    }
    let s = scale();
    let (x, y) = (px as f32 / s - PAD_X, py as f32 / s - TITLE_H - PAD_Y);
    let col = ((x / a().cw).floor() as i32).clamp(0, a().scr.cols - 1);
    let row = ((y / a().ch).floor() as i32).clamp(0, a().scr.rows - 1);
    let mut b = button as i32;
    if GetKeyState(VK_MENU.0 as i32) < 0 {
        b |= 8;
    }
    if GetKeyState(VK_CONTROL.0 as i32) < 0 {
        b |= 16;
    }
    if b & 32 != 0 {
        if a().mouse_last == (POINT { x: col, y: row }) {
            return true;
        }
    }
    a().mouse_last = POINT { x: col, y: row };
    if a().scr.mouse_sgr {
        send(format!("\x1b[<{};{};{}{}", b, col + 1, row + 1, if press { 'M' } else { 'm' }).as_bytes());
    } else if col < 223 && row < 223 {
        // X10 encoding has no release button: release is button 3
        let b = if press { b } else { 3 | (b & !3) };
        send(&[0x1b, b'[', b'M', (32 + b) as u8, (33 + col) as u8, (33 + row) as u8]);
    }
    true
}
fn selection_text() -> String {
    let (mut p, mut q) = (a().sel_a, a().sel_b);
    if p.y > q.y || (p.y == q.y && p.x > q.x) {
        std::mem::swap(&mut p, &mut q);
    }
    let mut out = String::new();
    for r in p.y..=q.y {
        let Some(l) = line_at(r) else { continue };
        let from = if r == p.y { p.x } else { 0 } as usize;
        let to = if r == q.y { q.x as usize } else { l.len() };
        let mut line: String = l.iter().take(to.min(l.len())).skip(from).filter(|c| c.attr & A_WIDE2 == 0).map(|c| c.ch).collect();
        if r != q.y {
            line.truncate(line.trim_end_matches(' ').len());
        }
        out += &line;
        if r != q.y {
            out += "\r\n";
        }
    }
    out
}
fn copy_selection() {
    if !a().has_sel {
        return;
    }
    let t = selection_text();
    if !t.is_empty() {
        clipboard_set_text(a().hwnd, &t);
    }
}
fn paste() {
    let Some(t) = clipboard_get_text(a().hwnd) else { return };
    if t.is_empty() {
        return;
    }
    // \r\n -> \r (Enter), como num teclado
    let mut u = t.replace("\r\n", "\r").replace('\n', "\r").into_bytes();
    if a().scr.bracketed_paste {
        let mut v = b"\x1b[200~".to_vec();
        v.extend(u);
        v.extend(b"\x1b[201~");
        u = v;
    }
    send(&u);
    a().view = 0;
}
fn new_window(cmd: bool) {
    let exe = std::env::current_exe().unwrap_or_default();
    let mut args = if cmd { "--cmd".to_string() } else { String::new() };
    if !a().scr.cwd.is_empty() {
        args += &format!(" --pasta \"{}\"", a().scr.cwd);
    }
    shell_open(&exe.to_string_lossy(), Some(&args));
}
fn select_all() {
    a().has_sel = true;
    a().sel_a = POINT { x: 0, y: 0 };
    a().sel_b = POINT { x: a().scr.cols, y: hist_count() + a().scr.rows - 1 };
}
fn context_menu(screen: POINT) {
    use ctxmenu::Item;
    let id = ctxmenu::show_items(
        a().hwnd,
        screen,
        &[
            Item::new(tr("Copiar"), 1).shortcut("Ctrl+Shift+C").disabled(!a().has_sel),
            Item::new(tr("Colar"), 2).shortcut("Ctrl+Shift+V"),
            Item::new(tr("Selecionar Tudo"), 3).shortcut("Ctrl+Shift+A"),
            Item::sep(),
            Item::new(tr("Limpar Rolagem"), 4).shortcut("Ctrl+K"),
            Item::sep(),
            Item::new(tr("Nova Janela com o PowerShell"), 5),
            Item::new(tr("Nova Janela com o Prompt de Comando"), 6),
            Item::sep(),
            Item::new(tr("Abrir Pasta no Finder"), 7).disabled(a().scr.cwd.is_empty()),
        ],
    );
    match id {
        1 => copy_selection(),
        2 => paste(),
        3 => select_all(),
        4 => {
            a().scr.history.clear();
            a().view = 0;
        }
        5 => new_window(false),
        6 => new_window(true),
        7 => {
            let finder = exe_dir().join("WacOSFinder.exe");
            let alvo = format!("\"{}\"", a().scr.cwd);
            if finder.exists() {
                shell_open(&finder.to_string_lossy(), Some(&alvo));
            } else {
                shell_open("explorer.exe", Some(&alvo));
            }
        }
        _ => {}
    }
    invalidate();
}

// ---- teclado: teclas especiais viram sequências VT; letras chegam pelo WM_CHAR
fn special_key(vk: u16) -> bool {
    let kd = app2d::key_down;
    let (ctrl, shift, alt) = (kd(VK_CONTROL.0), kd(VK_SHIFT.0), kd(VK_MENU.0));
    let m = 1 + shift as i32 + if alt { 2 } else { 0 } + if ctrl { 4 } else { 0 };
    let csi_ = |base: &str, fin: char| {
        if m > 1 {
            send(format!("\x1b[1;{m}{fin}").as_bytes());
        } else {
            send(base.as_bytes());
        }
    };
    let tilde = |n: i32| {
        if m > 1 {
            send(format!("\x1b[{n};{m}~").as_bytes());
        } else {
            send(format!("\x1b[{n}~").as_bytes());
        }
    };
    // atalhos do Terminal (Ctrl+Shift no lugar do Cmd)
    if ctrl && shift {
        match vk {
            0x43 => {
                copy_selection();
                return true;
            }
            0x56 => {
                paste();
                return true;
            }
            0x41 => {
                select_all();
                invalidate();
                return true;
            }
            0x4E => {
                new_window(a().is_cmd);
                return true;
            }
            0x57 => {
                unsafe {
                    let _ = PostMessageW(a().hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                return true;
            }
            _ => {}
        }
    }
    if ctrl && !shift && vk == 0x56 {
        paste(); // Ctrl+V cola (como Cmd+V)
        return true;
    }
    if ctrl && !shift && vk == 0x43 && a().has_sel {
        copy_selection(); // com seleção: copia
        a().has_sel = false;
        invalidate();
        return true;
    }
    if ctrl && !shift && vk == 0x4B {
        a().scr.history.clear(); // Cmd+K: limpa a rolagem
        a().view = 0;
        send(b"\x0c");
        return true;
    }
    if shift && (vk == VK_PRIOR.0 || vk == VK_NEXT.0) {
        let d = if vk == VK_PRIOR.0 { a().scr.rows - 1 } else { -(a().scr.rows - 1) };
        a().view = (a().view + d).clamp(0, hist_count());
        invalidate();
        return true;
    }
    let ac = a().scr.app_cursor && m == 1;
    let v = VIRTUAL_KEY(vk);
    match v {
        VK_UP | VK_DOWN | VK_RIGHT | VK_LEFT => {
            let f = match v {
                VK_UP => 'A',
                VK_DOWN => 'B',
                VK_RIGHT => 'C',
                _ => 'D',
            };
            if ac {
                send(format!("\x1bO{f}").as_bytes());
            } else {
                csi_(&format!("\x1b[{f}"), f);
            }
        }
        VK_HOME => csi_("\x1b[H", 'H'),
        VK_END => csi_("\x1b[F", 'F'),
        VK_INSERT => tilde(2),
        VK_DELETE => tilde(3),
        VK_PRIOR => tilde(5),
        VK_NEXT => tilde(6),
        VK_F1 => csi_("\x1bOP", 'P'),
        VK_F2 => csi_("\x1bOQ", 'Q'),
        VK_F3 => csi_("\x1bOR", 'R'),
        VK_F4 => csi_("\x1bOS", 'S'),
        VK_F5 => tilde(15),
        VK_F6 => tilde(17),
        VK_F7 => tilde(18),
        VK_F8 => tilde(19),
        VK_F9 => tilde(20),
        VK_F10 => tilde(21),
        VK_F11 => tilde(23),
        VK_F12 => tilde(24),
        VK_TAB if shift => send(b"\x1b[Z"),
        VK_SPACE if ctrl => send(&[0]),
        _ => return false,
    }
    true
}

fn hit_test_nc(h: HWND, l: LPARAM) -> LRESULT {
    let p = screen_to_client(h, l);
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(h, &mut rc);
    }
    let s = scale();
    unsafe {
        if !IsZoomed(h).as_bool() {
            let b = (6.0 * s) as i32;
            let (l_, r_, t_, b_) = (p.x < b, p.x >= rc.right - b, p.y < b, p.y >= rc.bottom - b);
            let ht = match (t_, b_, l_, r_) {
                (true, _, true, _) => HTTOPLEFT,
                (true, _, _, true) => HTTOPRIGHT,
                (_, true, true, _) => HTBOTTOMLEFT,
                (_, true, _, true) => HTBOTTOMRIGHT,
                (_, _, true, _) => HTLEFT,
                (_, _, _, true) => HTRIGHT,
                (true, _, _, _) => HTTOP,
                (_, true, _, _) => HTBOTTOM,
                _ => 0,
            };
            if ht != 0 {
                return LRESULT(ht as isize);
            }
        }
    }
    // arrasta pela barra, fora da faixa dos três botões (à esquerda ou, com semaforos_direita=1, à direita)
    let (bx, bxa) = (p.x as f32 / s, p.y as f32 / s);
    let fora = if semaforo::direita() { bx < client().0 - 72.0 } else { bx >= 84.0 };
    if bxa < TITLE_H && fora {
        return LRESULT(HTCAPTION as isize);
    }
    LRESULT(HTCLIENT as isize)
}

/// --foto: desenha num bitmap a 2x e salva
fn foto_salvar(p: &str) {
    let (cw, ch) = client();
    let r = (|| -> Result<()> {
        unsafe {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let bmp = wic.CreateBitmap((cw * 2.0) as u32, (ch * 2.0) as u32, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 192.0, dpiY: 192.0, ..Default::default() };
            let rt = d2d().CreateWicBitmapRenderTarget(&bmp, &props)?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            rt.BeginDraw();
            render_into(&rt);
            rt.EndDraw(None, None)?;
            salvar_png(&bmp, p)
        }
    })();
    println!("foto: {p} {r:?}");
}

/// Windows 10: o DWMWCP_ROUND não existe e a janela ficava com cantos retos e sem o contorno do Mac. O raio do recorte
/// em px (10 pt; 0 = sem recorte: Windows 11, maximizada, minimizada)
fn cantos_win10() -> i32 {
    let h = a().hwnd;
    if comum::squircle::win11() || h.0.is_null() || unsafe { IsZoomed(h).as_bool() || IsIconic(h).as_bool() } {
        return 0;
    }
    (10.0 * scale()).round() as i32
}
static CANTOS: Global<(i32, i32, i32)> = Global::new((0, 0, 0));
/// Windows 10: com o recorte o DWM tira a sombra da janela; a sombra própria do Mac (a mesma do Finder) no lugar dela
static SOMBRA: Global<Option<comum::tahoe::Shadow>> = Global::new(None);
fn sombra_update() {
    if let Some(sh) = SOMBRA.get().as_mut() {
        sh.set_active(a().active);
        sh.update();
    }
}

extern "system" fn wnd_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if A.get().is_none() || a().hwnd.0.is_null() {
            return DefWindowProcW(h, m, w_, l);
        }
        match m {
            WM_NCCALCSIZE if w_.0 != 0 => {
                if IsZoomed(h).as_bool() {
                    let p = &mut *(l.0 as *mut NCCALCSIZE_PARAMS);
                    let dpi = GetDpiForWindow(h);
                    let fx = GetSystemMetricsForDpi(SM_CXFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                    let fy = GetSystemMetricsForDpi(SM_CYFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                    p.rgrc[0].left += fx;
                    p.rgrc[0].right -= fx;
                    p.rgrc[0].top += fy;
                    p.rgrc[0].bottom -= fy;
                }
                return LRESULT(0);
            }
            // Windows 10 com o recorte de cantos (cantos_win10): sem o quadro do DWM o Windows pintava por cima, no
            // arrastar e ao ativar, a barra clássica (os três botões do Windows 95)
            // o tema do Windows desenha a barra clássica por estas duas (WM_NCUAHDRAWCAPTION/FRAME, sem documentação)
            // quando a janela está sem o quadro do DWM: também no arrastar, por fora do WM_NCPAINT
            0x00AE | 0x00AF if CANTOS.get().2 != 0 => return LRESULT(0),
            WM_NCPAINT if CANTOS.get().2 != 0 => return LRESULT(0),
            WM_NCACTIVATE if CANTOS.get().2 != 0 => return DefWindowProcW(h, m, w_, LPARAM(-1)),
            WM_SETTEXT => return comum::app2d::troca_titulo(h, || DefWindowProcW(h, m, w_, l)),
            WM_NCHITTEST => return hit_test_nc(h, l),
            WM_NCLBUTTONDBLCLK if w_.0 == HTCAPTION as usize => ampliacao::alternar(h), // a mesma animação do botão verde
            WM_GETMINMAXINFO => {
                let s = scale();
                (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (320.0 * s) as i32, y: (160.0 * s) as i32 };
            }
            WM_SIZE => {
                if let Some(r) = &a().hrt {
                    let _ = r.Resize(&D2D_SIZE_U { width: loword(l.0 as usize), height: hiword(l.0 as usize) });
                }
                comum::squircle::recorte_win10(h, cantos_win10(), &mut *CANTOS.get());
                if a().scr.cols > 0 {
                    apply_size();
                }
                invalidate();
            }
            WM_DPICHANGED => {
                let r = &*(l.0 as *const RECT);
                a().rt = None;
                a().hrt = None;
                let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(h, &mut ps);
                if a().foto.is_none() {
                    render();
                }
                let _ = EndPaint(h, &ps);
            }
            WM_ACTIVATE => {
                a().active = loword(w_.0) != WA_INACTIVE || a().foto.is_some();
                invalidate();
                sombra_update();
            }
            WM_WINDOWPOSCHANGED => {
                sombra_update();
                return DefWindowProcW(h, m, w_, l); // WM_SIZE e WM_MOVE
            }
            WM_TERM_OUTPUT | WM_TIMER if m == WM_TERM_OUTPUT || w_.0 == OUTPUT_TIMER => {
                let Some(mut pump) = a().output.take() else { return LRESULT(0) };
                if pump.timed != (m == WM_TIMER) {
                    a().output = Some(pump);
                    return LRESULT(0);
                }
                if !pump.timed && pump.offset == pump.chunk.len() {
                    // Earlier UI turns may already have consumed this notification's data.
                    let Ok(next) = pump.rx.try_recv() else {
                        a().output = Some(pump);
                        return LRESULT(0);
                    };
                    pump.chunk = next;
                    pump.offset = 0;
                }
                let before = a().scr.cwd.clone();
                let hb = a().scr.history.len();
                let start = std::time::Instant::now();
                let more = pump.drain(feed, || start.elapsed() >= std::time::Duration::from_millis(3));
                if more && !pump.timed {
                    // WM_TIMER yields to keyboard and paint even when the pipe is saturated.
                    pump.timed = SetTimer(h, OUTPUT_TIMER, 10, None) != 0;
                    if !pump.timed {
                        // Each subsequent chunk has its own wakeup. Finish just this one.
                        feed(&pump.chunk[pump.offset..]);
                        pump.offset = pump.chunk.len();
                    }
                } else if !more && pump.timed {
                    let _ = KillTimer(h, OUTPUT_TIMER);
                    pump.timed = false;
                }
                a().output = Some(pump);
                if !a().reply.is_empty() {
                    let r = std::mem::take(&mut a().reply);
                    send(r.as_bytes());
                }
                if a().view > 0 {
                    // olhando o histórico: fica parado
                    a().view = hist_count().min(a().view + (a().scr.history.len() as i32 - hb as i32));
                }
                if a().scr.cwd != before {
                    set_title();
                }
                invalidate();
            }
            WM_TERM_EXIT => {
                let _ = DestroyWindow(h); // como no Mac: fecha se o shell saiu bem
            }
            WM_FOTO_CMD => {
                feed(FOTO_SESSAO.as_bytes());
                a().reply.clear();
                set_title();
                invalidate();
                SetTimer(h, 9, 300, None);
            }
            WM_TIMER if w_.0 == 9 => {
                let _ = KillTimer(h, 9);
                let p = a().foto.clone().unwrap();
                foto_salvar(&p);
                let _ = DestroyWindow(h);
            }
            WM_CHAR => {
                let c = w_.0 as u16;
                if COME_CHAR.swap(false, Ordering::Relaxed) && c < 32 {
                    return LRESULT(0);
                }
                if app2d::key_down(VK_CONTROL.0) && app2d::key_down(VK_SHIFT.0) && c < 32 {
                    return LRESULT(0); // atalhos já tratados
                }
                a().has_sel = false;
                a().view = 0;
                if (0xD800..=0xDBFF).contains(&c) {
                    a().high = c;
                    return LRESULT(0);
                }
                let s = if (0xDC00..=0xDFFF).contains(&c) && a().high != 0 {
                    let hi = std::mem::take(&mut a().high);
                    String::from_utf16_lossy(&[hi, c])
                } else if c == 0x08 {
                    send(b"\x7f"); // Backspace
                    invalidate();
                    return LRESULT(0);
                } else {
                    String::from_utf16_lossy(&[c])
                };
                send(s.as_bytes());
                invalidate();
            }
            WM_SYSCHAR => {
                let s = String::from_utf16_lossy(&[w_.0 as u16]);
                send(format!("\x1b{s}").as_bytes()); // Alt+tecla
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let vk = w_.0 as u16;
                if vk == VK_F4.0 && app2d::key_down(VK_MENU.0) {
                    return DefWindowProcW(h, m, w_, l);
                }
                COME_CHAR.store(false, Ordering::Relaxed);
                if special_key(vk) {
                    if (0x41..=0x5A).contains(&vk) && app2d::key_down(VK_CONTROL.0) {
                        COME_CHAR.store(true, Ordering::Relaxed); // o WM_CHAR desse atalho não vai ao shell
                    }
                    if vk != VK_PRIOR.0 && vk != VK_NEXT.0 {
                        a().view = 0;
                    }
                    invalidate();
                    return LRESULT(0);
                }
                return DefWindowProcW(h, m, w_, l);
            }
            WM_MOUSEWHEEL => {
                let lines = (wheel_delta(w_) / 120.0) as i32 * 3;
                let mut p = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
                let _ = ScreenToClient(h, &mut p);
                if lines != 0 && mouse_report(if lines > 0 { 64 } else { 65 }, p.x, p.y, true) {
                    for _ in 1..lines.abs() / 3 {
                        mouse_report(if lines > 0 { 64 } else { 65 }, p.x, p.y, true);
                    }
                    return LRESULT(0);
                }
                if a().scr.use_alt {
                    let up = lines > 0;
                    let seq: &[u8] = match (up, a().scr.app_cursor) {
                        (true, true) => b"\x1bOA",
                        (true, false) => b"\x1b[A",
                        (false, true) => b"\x1bOB",
                        (false, false) => b"\x1b[B",
                    };
                    for _ in 0..lines.abs() {
                        send(seq);
                    }
                    return LRESULT(0);
                }
                a().view = (a().view + lines).clamp(0, hist_count());
                invalidate();
            }
            WM_LBUTTONDOWN => {
                let s = scale();
                let (x, y) = (get_x_lparam(l) as f32 / s, get_y_lparam(l) as f32 / s);
                if y < TITLE_H {
                    for k in 0..3 {
                        if (x - semaforo::luz_x(k as i32, client().0, 19.0, 23.0)).abs() <= 9.0 && (y - TITLE_H / 2.0).abs() <= 9.0 {
                            if !comum::elastico::segurar(h, k as i32) {
                                return LRESULT(0);
                            }
                            match k {
                                0 => {
                                    let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
                                }
                                1 => {
                                    let _ = ShowWindow(h, SW_MINIMIZE);
                                }
                                _ => ampliacao::alternar(h),
                            }
                            return LRESULT(0);
                        }
                    }
                    return LRESULT(0);
                }
                if mouse_report(0, get_x_lparam(l), get_y_lparam(l), true) {
                    a().mouse_down = true;
                    SetCapture(h);
                    return LRESULT(0);
                }
                let c = cell_at(get_x_lparam(l), get_y_lparam(l));
                a().sel_a = c;
                a().sel_b = c;
                a().selecting = true;
                a().has_sel = false;
                SetCapture(h);
                invalidate();
            }
            WM_LBUTTONDBLCLK => {
                // duas vezes: seleciona a palavra
                let p = cell_at(get_x_lparam(l), get_y_lparam(l));
                let Some(ln_) = line_at(p.y) else { return LRESULT(0) };
                let word = |c: i32| c >= 0 && (c as usize) < ln_.len() && !matches!(ln_[c as usize].ch, ' ' | '"' | '\'' | '(' | ')');
                let mut x1 = p.x.min(ln_.len() as i32 - 1);
                let mut x2 = x1;
                if !word(x1) {
                    return LRESULT(0);
                }
                while word(x1 - 1) {
                    x1 -= 1;
                }
                while word(x2 + 1) {
                    x2 += 1;
                }
                a().sel_a = POINT { x: x1, y: p.y };
                a().sel_b = POINT { x: x2 + 1, y: p.y };
                a().has_sel = true;
                invalidate();
            }
            WM_MOUSEMOVE => {
                let s = scale();
                let (x, y) = (get_x_lparam(l) as f32 / s, get_y_lparam(l) as f32 / s);
                // a faixa dos três botões: à esquerda (84 pt) ou, com semaforos_direita=1, à direita
                let cw = client().0;
                let hl = y < TITLE_H && if semaforo::direita() { x > cw - 72.0 } else { x < 84.0 };
                let g = semaforo::luz_x(2, cw, 19.0, 23.0);
                ampliacao::verde(h, hl && (g - 7.0..g + 16.0).contains(&x));
                if hl != a().hover_lights {
                    a().hover_lights = hl;
                    invalidate();
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut t);
                }
                let held = [(0x1usize, 0u8), (0x10, 1), (0x2, 2)].iter().find(|(k, _)| w_.0 & k != 0).map(|&(_, b)| b); // MK_LBUTTON, MK_MBUTTON, MK_RBUTTON
                if !a().selecting && y >= TITLE_H && (a().scr.mouse == 1003 || (a().scr.mouse == 1002 && held.is_some())) {
                    mouse_report(32 + held.unwrap_or(3), get_x_lparam(l), get_y_lparam(l), true);
                }
                if a().selecting {
                    a().sel_b = cell_at(get_x_lparam(l), get_y_lparam(l));
                    a().has_sel = a().sel_a.x != a().sel_b.x || a().sel_a.y != a().sel_b.y;
                    invalidate();
                }
            }
            WM_MOUSELEAVE => {
                ampliacao::verde(h, false);
                if a().hover_lights {
                    a().hover_lights = false;
                    invalidate();
                }
            }
            WM_LBUTTONUP => {
                if a().selecting {
                    a().selecting = false;
                    let _ = ReleaseCapture();
                } else if a().mouse_down {
                    a().mouse_down = false;
                    let _ = ReleaseCapture();
                    mouse_report(0, get_x_lparam(l), get_y_lparam(l), false);
                }
            }
            WM_MBUTTONDOWN | WM_RBUTTONDOWN => {
                if get_y_lparam(l) as f32 / scale() >= TITLE_H {
                    mouse_report(if m == WM_MBUTTONDOWN { 1 } else { 2 }, get_x_lparam(l), get_y_lparam(l), true);
                }
            }
            WM_MBUTTONUP => {
                mouse_report(1, get_x_lparam(l), get_y_lparam(l), false);
            }
            WM_RBUTTONUP => {
                if !mouse_report(2, get_x_lparam(l), get_y_lparam(l), false) {
                    context_menu(to_screen_pt(h, get_x_lparam(l), get_y_lparam(l)));
                }
            }
            WM_SETCURSOR => {
                if loword(l.0 as usize) == HTCLIENT {
                    let mut p = POINT::default();
                    let _ = GetCursorPos(&mut p);
                    let _ = ScreenToClient(h, &mut p);
                    SetCursor(LoadCursorW(None, if p.y as f32 / scale() >= TITLE_H { IDC_IBEAM } else { IDC_ARROW }).unwrap_or_default());
                    return LRESULT(1);
                }
                return DefWindowProcW(h, m, w_, l);
            }
            WM_CLOSE => {
                if pode_fechar() {
                    let _ = DestroyWindow(h);
                }
            }
            WM_DESTROY => {
                JANELA.store(0, Ordering::SeqCst);
                a().input.take();
                let _ = KillTimer(h, OUTPUT_TIMER);
                a().output.take();
                if let Some(child) = a().proc_.take() {
                    let _ = TerminateProcess(HANDLE(child.0 as *mut c_void), 0);
                }
                if !a().pc.is_invalid() {
                    let pc = std::mem::take(&mut a().pc).0;
                    // Closing a pseudoconsole can wait on its output pipe.
                    let _ = std::thread::Builder::new().spawn(move || ClosePseudoConsole(HPCON(pc)));
                }
                PostQuitMessage(0);
            }
            _ => return DefWindowProcW(h, m, w_, l),
        }
        LRESULT(0)
    }
}
fn to_screen_pt(h: HWND, x: i32, y: i32) -> POINT {
    let mut p = POINT { x, y };
    unsafe {
        let _ = ClientToScreen(h, &mut p);
    }
    p
}

/// ícone da janela a partir do PNG (como o PackIcon do C++)
fn pack_icon(png: &std::path::Path, px: u32) -> HICON {
    (|| -> Result<HICON> {
        unsafe {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let p = wz(&png.to_string_lossy());
            let dec = wic.CreateDecoderFromFilename(pc(&p), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
            let fr = dec.GetFrame(0)?;
            let scl = wic.CreateBitmapScaler()?;
            scl.Initialize(&fr, px, px, WICBitmapInterpolationModeFant)?;
            let cv = wic.CreateFormatConverter()?;
            cv.Initialize(&scl, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
            let mut bits = vec![0u8; (px * px * 4) as usize];
            cv.CopyPixels(std::ptr::null(), px * 4, &mut bits)?;
            let color = CreateBitmap(px as i32, px as i32, 1, 32, Some(bits.as_ptr() as *const c_void));
            let mask = CreateBitmap(px as i32, px as i32, 1, 1, None);
            let ii = ICONINFO { fIcon: TRUE, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
            let ic = CreateIconIndirect(&ii);
            let _ = DeleteObject(mask);
            let _ = DeleteObject(color);
            ic
        }
    })()
    .unwrap_or_default()
}

fn main() {
    if !app2d::init() {
        std::process::exit(1);
    }
    let foto = arg_valor("--foto");
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut is_cmd, mut start, mut run) = (false, String::new(), String::new());
    let mut i = 0;
    while i < args.len() {
        let x = args[i].to_lowercase();
        if x == "--cmd" {
            is_cmd = true;
        } else if x == "--pasta" && i + 1 < args.len() {
            i += 1;
            start = args[i].clone();
        } else if x == "--executar" && i + 1 < args.len() {
            i += 1;
            run = args[i].clone();
        } else if x == "--foto" {
            i += 1;
        } else if !x.starts_with('-') {
            start = args[i].clone();
        }
        i += 1;
    }
    while start.ends_with('"') {
        start.pop();
    }
    if start.is_empty() {
        start = std::env::var("USERPROFILE").unwrap_or_default();
    }
    // fontes: a do Mac se houver; célula = largura do "M" e altura da linha
    let pick = |nomes: &[&str], def: &str| nomes.iter().find(|n| app2d::has_font(n)).map(|n| n.to_string()).unwrap_or(def.to_string());
    let mono = pick(&["SF Mono", "Menlo", "Cascadia Mono", "Consolas"], "Consolas");
    let ui = pick(&["SF Pro Text", "Inter", "Segoe UI Variable Text"], "Segoe UI");
    let mk = |fam: &str, sz: f32, wt: DWRITE_FONT_WEIGHT| {
        let f = cjk::format_ltr(dw(), fam, wt, DWRITE_FONT_STYLE_NORMAL, sz, "pt-br").expect("fonte"); // terminal: sempre da esquerda para a direita
        unsafe {
            let _ = comum::cjk::quebrar(&f, DWRITE_WORD_WRAPPING_NO_WRAP);
        }
        f
    };
    let px = FONT_PT * 96.0 / 72.0;
    let nerd = reserva_nerd();
    let mk_mono = |wt| {
        let f = mk(&mono, px, wt);
        if let (Some(fb), Ok(t1)) = (&nerd, f.cast::<IDWriteTextFormat1>()) {
            unsafe {
                let _ = t1.SetFontFallback(fb);
            }
        }
        f
    };
    let tf_mono = mk_mono(DWRITE_FONT_WEIGHT_NORMAL);
    let tf_title = mk(&ui, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD);
    unsafe {
        let _ = tf_title.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    }
    let (mut cw, mut chh, mut base) = (7.0, 15.0, 12.0);
    unsafe {
        if let Ok(l) = dw().CreateTextLayout(&w("MMMMMMMMMM"), &tf_mono, 1000.0, 100.0) {
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = l.GetMetrics(&mut m);
            cw = m.widthIncludingTrailingWhitespace / 10.0;
            chh = m.height.ceil();
            let mut lm = [DWRITE_LINE_METRICS::default()];
            let mut n = 0;
            if l.GetLineMetrics(Some(&mut lm), &mut n).is_ok() {
                base = lm[0].baseline;
            }
        }
    }
    *A.get() = Some(App {
        hwnd: HWND::default(),
        scr: Screen { cwd: start.clone(), ..Default::default() },
        ps: Parser::default(),
        reply: String::new(),
        rt: None,
        hrt: None,
        tf_mono_b: mk_mono(DWRITE_FONT_WEIGHT_BOLD),
        tf_mono,
        tf_title,
        cw,
        ch: chh,
        base,
        active: true,
        hover_lights: false,
        mouse_last: POINT::default(),
        mouse_down: false,
        shown: false,
        view: 0,
        selecting: false,
        has_sel: false,
        sel_a: POINT::default(),
        sel_b: POINT::default(),
        is_cmd,
        shell_name: "powershell".into(),
        run,
        pc: HPCON::default(),
        input: None,
        output: None,
        proc_: None,
        high: 0,
        foto: foto.clone(),
    });
    unsafe {
        let hi: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let png = install_dir().join("icones").join("sequoia").join("Terminal.png");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hi,
            hCursor: LoadCursorW(None, IDC_IBEAM).unwrap_or_default(),
            hIcon: pack_icon(&png, 48),
            hIconSm: pack_icon(&png, 16),
            lpszClassName: w!("TerminalMacJanela"),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        // 80×24, como o Terminal abre, em cascata se já houver outra janela
        let mut cur = POINT::default();
        let _ = GetCursorPos(&mut cur);
        let mon = MonitorFromPoint(cur, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let sc = dx as f32 / 96.0;
        let ww = ((80.0 * cw + 2.0 * PAD_X + 6.0) * sc).ceil() as i32;
        let hh = ((24.0 * chh + TITLE_H + 2.0 * PAD_Y) * sc).ceil() as i32;
        let mut x = (mi.rcWork.left + mi.rcWork.right - ww) / 2;
        let mut y = mi.rcWork.top + (mi.rcWork.bottom - mi.rcWork.top - hh) / 3;
        let mut outras = 0;
        let mut o = FindWindowW(w!("TerminalMacJanela"), None).unwrap_or_default();
        while !o.0.is_null() {
            outras += 1;
            o = FindWindowExW(None, o, w!("TerminalMacJanela"), None).unwrap_or_default();
        }
        x += outras * (22.0 * sc) as i32;
        y += outras * (22.0 * sc) as i32;
        a().scr.init(80, 24);
        let Ok(h) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("TerminalMacJanela"), w!("Terminal"), WS_OVERLAPPEDWINDOW, x, y, ww, hh, None, None, hi, None) else { std::process::exit(1) };
        a().hwnd = h;
        app2d::s().wnd = h;
        JANELA.store(h.0 as isize, Ordering::SeqCst);
        if foto.is_none() {
            ampliacao::janela(h); // abrir e fechar animados (o Shell anima)
            let cloak = BOOL(1);
            let _ = DwmSetWindowAttribute(h, DWMWA_CLOAK, &cloak as *const _ as *const c_void, 4);
        }
        let dm = BOOL(1);
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(20), &dm as *const _ as *const c_void, 4);
        let border = app2d::colorref(88, 88, 92);
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(34), &border as *const _ as *const c_void, 4);
        let mg = MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 1, cyBottomHeight: 0 };
        let _ = DwmExtendFrameIntoClientArea(h, &mg);
        let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER);
        apply_size();
        if foto.is_some() {
            // a foto não abre shell nenhum (nada de histórico gravado, nada da pasta da pessoa): só a sessão de exemplo
            a().scr.cwd = FOTO_PASTA.into();
        } else if !start_shell(&start, a().scr.cols, a().scr.rows) {
            message_box(&tr("Não foi possível abrir o shell."), &tr("Terminal"), MB_ICONERROR);
            std::process::exit(1);
        }
        set_title();
        if foto.is_some() {
            // teste: a janela não aparece; a sessão de exemplo entra logo depois
            let _ = SetTimer(h, 8, 300, Some(foto_cmd));
        } else {
            let _ = ShowWindow(h, SW_SHOWNORMAL);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
extern "system" fn foto_cmd(h: HWND, _: u32, id: usize, _: u32) {
    unsafe {
        let _ = KillTimer(h, id);
        let _ = PostMessageW(h, WM_FOTO_CMD, WPARAM(0), LPARAM(0));
    }
}
