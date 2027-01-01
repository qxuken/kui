//! Solar Shift, small procedural edition. No WASI, allocator or host imports.
//! The worker calls these exports serially. All offsets refer to linear memory.
#![no_std]
use core::arch::wasm32;

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    wasm32::unreachable()
}
static mut IN: [u8; 4096] = [0; 4096];
static mut OUT: [u8; 65536] = [0; 65536];
static mut GAME: Game = Game::new();
#[unsafe(no_mangle)]
pub extern "C" fn surface_abi() -> u32 {
    0x10000
}
#[unsafe(no_mangle)]
pub extern "C" fn inbox() -> *mut u8 {
    (&raw mut IN).cast()
}
#[unsafe(no_mangle)]
pub extern "C" fn outbox() -> *mut u8 {
    (&raw mut OUT).cast()
}

struct Frame(usize);
impl Frame {
    fn bytes(&mut self, b: &[u8]) {
        let start = self.0;
        self.0 += b.len();
        unsafe {
            OUT[start..self.0].copy_from_slice(b);
        }
    }
    fn b(&mut self, b: u8) {
        self.bytes(&[b])
    }
    fn int(&mut self, n: u32) {
        self.bytes(&n.to_le_bytes())
    }
    fn f(&mut self, n: f32) {
        self.int(n.to_bits())
    }
    fn name(&mut self, b: &[u8]) {
        self.b(b.len() as u8);
        self.bytes(b)
    }
    fn text(&mut self, b: &[u8], c: u32, size: f32) {
        self.b(3);
        self.bytes(&(b.len() as u16).to_le_bytes());
        self.bytes(b);
        self.int(c);
        self.f(size);
        self.b(1)
    }
    fn group(&mut self, tag: u8, h: f32, n: u8) {
        self.b(tag);
        self.f(-1.);
        self.f(h);
        self.int(0x100e24ff);
        self.f(if tag == 2 { 18. } else { 0. });
        self.f(0.);
        self.b(1);
        self.b(n)
    }
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: u32, r: f32) {
        self.b(1);
        self.f(x);
        self.f(y);
        self.f(w);
        self.f(h);
        self.int(c);
        self.f(r)
    }
    fn layer(&mut self, id: u32) -> usize {
        self.int(id);
        self.int(0);
        self.0
    }
    fn finish(&self, start: usize) {
        unsafe {
            OUT[start - 4..start].copy_from_slice(&((self.0 - start) as u32).to_le_bytes());
        }
    }
}
const MINT: u32 = 0x59ffe4ff;
const WHITE: u32 = 0xfff5dcff;
const PINK: u32 = 0xff588aff;
struct Game {
    phase: usize,
    score: u32,
    y: f32,
    previous: f64,
    travel: f32,
    taken: [bool; 7],
    size: (f32, f32),
    serial: u32,
    sky: u32,
}
impl Game {
    const fn new() -> Self {
        Self {
            phase: 0,
            score: 0,
            y: 0.45,
            previous: 0.,
            travel: 0.,
            taken: [false; 7],
            size: (0., 0.),
            serial: 0,
            sky: 0,
        }
    }
    fn frame(&mut self, buf: &[u8]) -> usize {
        let float = |i: usize| f32::from_le_bytes(buf[i..i + 4].try_into().unwrap());
        let w = float(4);
        let h = (float(8) - 104.).max(1.);
        let now = f64::from_le_bytes(buf[12..20].try_into().unwrap());
        let p = 25 + buf[24] as usize;
        if buf.len() > p + 16 {
            self.phase = match self.phase {
                1 => 2,
                2 => 1,
                _ => {
                    self.y = 0.45;
                    self.travel = 0.;
                    self.score = 0;
                    self.taken = [false; 7];
                    1
                }
            };
            self.previous = now;
        }
        let dt = (now - self.previous).clamp(0., 0.05) as f32;
        self.previous = now;
        let old = self.travel;
        if self.phase == 1 {
            if buf[24] > 0 {
                self.y += ((float(p + 4) / h).clamp(0.08, 0.88) - self.y) * dt * 12.;
            }
            self.travel += dt * (0.23 + 0.003 * self.score as f32).min(0.56);
        }
        self.serial += 2;
        let mut f = Frame(0);
        f.b((self.phase == 1) as u8);
        f.bytes(&[0; 5]);
        f.group(1, -1., 3);
        f.group(2, 56., 3);
        f.text(b"SOLAR SHIFT   /   WASM", PINK, 18.);
        f.group(1, 0., 0);
        let mut score = *b"CRYSTALS  000";
        let mut n = self.score;
        for digit in score[10..].iter_mut().rev() {
            *digit += (n % 10) as u8;
            n /= 10;
        }
        f.text(&score, WHITE, 16.);
        f.b(4);
        f.f(-1.);
        f.f(-1.);
        f.name(b"flight");
        let label = b"Flight area. Click to play or pause.";
        f.bytes(&(label.len() as u16).to_le_bytes());
        f.bytes(label);
        f.name(b"toggle");
        f.b(2);
        if self.size != (w, h) {
            self.size = (w, h);
            self.sky = self.serial - 1;
            let start = f.layer(self.sky);
            for i in 0..88 {
                let c = 0x130e36ff + (i * 0x01010100);
                f.rect(0., i as f32 * h / 88., w, h / 88. + 1., c, 0.);
            }
            let r = h * 0.31;
            f.rect(w * 0.73 - r, h * 0.25, 2. * r, 2. * r, 0xff9972ff, r);
            for i in 0..18 {
                f.rect(
                    w * 0.73 - r,
                    h * 0.53 + i as f32 * r / 15.,
                    2. * r,
                    1. + i as f32 * 0.21,
                    0x481e58ff,
                    0.,
                );
            }
            for i in 0..120 {
                let top = h * (0.78 + 0.14 * ((i * 13 % 57) as f32 / 57.));
                f.rect(
                    w * i as f32 / 120.,
                    top,
                    w / 120. + 1.,
                    h - top,
                    0x271844ff,
                    0.,
                );
            }
            f.finish(start)
        } else {
            f.layer(self.sky);
        }
        let start = f.layer(self.serial);
        for i in 0..180 {
            let x = (1. + (i * 71 % 181) as f32 / 181.
                - (self.travel * (0.12 + 0.1 * (i % 5) as f32)) % 1.)
                % 1.;
            f.rect(
                w * x,
                h * (i * 41 % 211) as f32 / 240.,
                if i % 8 == 0 { 5. } else { 2. },
                2.,
                0xffeaffaa,
                0.,
            );
        }
        let k = (w / 760.).min(h / 420.).clamp(0.4, 1.4);
        for (i, y) in [0.52, 0.34, 0.64, 0.23, 0.71, 0.19, 0.76]
            .into_iter()
            .enumerate()
        {
            let x = |t: f32| (1.6 + 0.17 * i as f32 - t % 1.19) % 1.19 - 0.07;
            let mine = i % 3 == 2;
            if x(old) < x(self.travel) {
                self.taken[i] = false;
            }
            if self.taken[i] {
                continue;
            }
            let a = x(self.travel) * w;
            let b = y * h;
            if self.phase == 1 && (a - 0.17 * w).abs() < 34. * k && (b - self.y * h).abs() < 25. * k
            {
                if mine {
                    self.phase = 3;
                } else {
                    self.score += 1;
                    self.taken[i] = true;
                    continue;
                }
            }
            if mine {
                f.rect(a - 20. * k, b - 20. * k, 40. * k, 40. * k, PINK, 20. * k);
                f.rect(
                    a - 13. * k,
                    b - 13. * k,
                    26. * k,
                    26. * k,
                    0x2d174aff,
                    13. * k,
                );
                f.rect(a - 6. * k, b - 6. * k, 12. * k, 12. * k, WHITE, 6. * k);
            } else {
                for j in -5i32..=5 {
                    let span = (6 - j.abs()) as f32 * 3. * k;
                    f.rect(
                        a - span,
                        b + j as f32 * 3. * k,
                        span * 2.,
                        3. * k + 1.,
                        if j < 0 { MINT } else { 0x16bfcfff },
                        0.,
                    );
                }
            }
        }
        let (x, y) = (0.17 * w, self.y * h);
        f.rect(x - 66. * k, y - 4. * k, 54. * k, 8. * k, PINK, 2.);
        for j in -4i32..=4 {
            let t = j.abs() as f32;
            f.rect(
                x - 26. * k,
                y + j as f32 * 4. * k,
                (60. - 11. * t) * k,
                4. * k + 1.,
                if j < 0 { WHITE } else { 0x77dfffff },
                0.,
            );
        }
        f.rect(x - 8. * k, y - 8. * k, 20. * k, 8. * k, 0x171342ff, 3.);
        f.finish(start);
        f.group(2, 48., 1);
        let labels: [&[u8]; 4] = [
            b"CLICK TO LAUNCH",
            b"CLICK TO PAUSE",
            b"PAUSED  /  CLICK TO RESUME",
            b"SHIP LOST  /  CLICK TO RETRY",
        ];
        f.text(labels[self.phase], MINT, 14.);
        f.0
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn tick(len: usize) -> usize {
    // The module has one instance per process. No host callbacks or reentry.
    let bytes = unsafe { &IN[..len] };
    if bytes[0] == 1 {
        loop {
            core::hint::spin_loop()
        }
    }
    if bytes[0] == 2 && wasm32::memory_grow::<0>(128) == usize::MAX {
        wasm32::unreachable()
    }
    unsafe { (*(&raw mut GAME)).frame(bytes) }
}
