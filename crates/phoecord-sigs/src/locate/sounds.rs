//! The in-app sound player the `sound-volume-<n>` tweak turns down.
//!
//! `discord-desktop-platform/src/sounds.rs` plays notification, call and UI
//! sounds through its own rodio stream. Every play goes through one function
//! that takes the sound's volume as an `f32` and puts it in the command it
//! sends to the audio thread, so scaling that argument on entry scales every
//! sound it plays. The function that logs `notification sound: playing` calls
//! it through a thunk that passes the volume on untouched, and one other
//! function, the delayed play, calls it directly. The macOS arm64 thunk sets
//! two arguments and tail-jumps to the player instead of calling it.

use crate::{
    Found,
    index::{Func, Index, Isa, op::Op},
};

/// The play function, which takes the sound's volume as an `f32` argument.
pub fn play(ix: &Index<'_>) -> Found<usize> {
    let notify = ix
        .literal(b"notification sound: playing")
        .one("notification sound")?;
    let mut found = Vec::new();
    for callee in notify.calls() {
        let Ok(thunk) = ix.func(callee) else {
            continue;
        };
        let inner = through_thunk(ix, &thunk).or_else(|| seen_through_thunk(ix, &thunk));
        if let Some(inner) = inner
            && !found.contains(&inner)
        {
            found.push(inner);
        }
    }
    match found[..] {
        [inner] => Ok(inner),
        [] => Err(format!("{notify:?} passes no volume to a sound player")),
        _ => Err(format!(
            "{notify:?} passes a volume to {} sound players",
            found.len()
        )),
    }
}

/// `player` itself, when the index already saw through the thunk to it: an
/// arm64 thunk that only sets arguments and tail-jumps reads as an outlined
/// stub, so the call to it reads as a call to the player. Then one of the
/// player's callers is that thunk.
fn seen_through_thunk(ix: &Index<'_>, player: &Func<'_>) -> Option<usize> {
    if ix.isa != Isa::Aarch64 {
        return None;
    }
    player
        .callers()
        .iter()
        .any(|thunk| through_thunk(ix, thunk) == Some(player.start))
        .then_some(player.start)
}

/// The floating-point register the volume arrives in: the fourth argument's
/// `xmm3` on Win64, the first float argument's `xmm0` or `s0` elsewhere.
const fn volume_register(isa: Isa) -> u8 {
    match isa {
        Isa::X86_64 { win64: true } => 3,
        _ => 0,
    }
}

/// What a function's opening instructions do with the volume register.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Volume {
    /// No opening instruction names it.
    Untouched,
    /// The first that names it copies it somewhere with a plain move.
    Saved,
    /// The first that names it writes or computes with it, or the code does not
    /// decode.
    Clobbered,
}

/// The one function `thunk` calls (or, with no call, tail-jumps to), when
/// `thunk` is short, leaves the volume alone, and the callee saves the volume
/// and is called only by `thunk` and one other function (so a shared helper is
/// never taken).
fn through_thunk(ix: &Index<'_>, thunk: &Func<'_>) -> Option<usize> {
    const MOST: usize = 0x80;
    if thunk.size() > MOST || volume(ix, thunk) != Volume::Untouched {
        return None;
    }
    let steps = thunk.flat_steps();
    let calls = steps
        .iter()
        .filter_map(|step| {
            if let Op::Call(callee) = step.op {
                Some(callee)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    let thunk_end = thunk.start + thunk.size();
    let tail_jumps = steps
        .iter()
        .filter_map(|step| match step.op {
            Op::Jump(target) if !(thunk.start..thunk_end).contains(&target) => Some(target),
            _ => None,
        })
        .collect::<Vec<_>>();
    let (inner, tail) = match (&calls[..], &tail_jumps[..]) {
        ([inner], _) => (*inner, false),
        ([], [inner]) => (*inner, true),
        _ => return None,
    };
    let player = ix.func(inner).ok()?;
    if player.start != inner || volume(ix, &player) != Volume::Saved {
        return None;
    }
    // A thunk that only jumps is itself a stub `flat_callers` would see through.
    let callers = if tail {
        player.callers()
    } else {
        player.flat_callers()
    };
    let callers = callers.iter().collect::<Vec<_>>();
    let [first, second] = callers[..] else {
        return None;
    };
    (first.start == thunk.start || second.start == thunk.start).then_some(inner)
}

/// How far into a function the player saves the volume. Build 2498's Windows
/// player takes an early return first, about 30 instructions in.
const HEAD: usize = 64;

fn volume(ix: &Index<'_>, func: &Func<'_>) -> Volume {
    match ix.isa {
        Isa::X86_64 { .. } => x86::volume(ix, func),
        Isa::Aarch64 => ix
            .image
            .read(func.start, func.size())
            .map_or(Volume::Clobbered, arm64::volume),
        Isa::Thumb2 => Volume::Clobbered,
    }
}

mod arm64 {
    use super::{HEAD, Volume};

    /// What the opening instructions of `code` do with `v0` (`s0`), the
    /// volume. Saved is a register copy of it (`mov vD.16b, v0.16b`,
    /// `fmov sD, s0`) or a store of it; any other floating-point or SIMD
    /// instruction naming register 0 clobbers it. The scan stops untouched at
    /// the first branch, call or return.
    pub(super) fn volume(code: &[u8]) -> Volume {
        let (words, _) = code.as_chunks::<4>();
        for word in words.iter().take(HEAD).map(|w| u32::from_le_bytes(*w)) {
            if let Some(found) = names_v0(word) {
                return found;
            }
            if leaves(word) {
                break;
            }
        }
        Volume::Untouched
    }

    /// What `word` does with `v0`, when it names it.
    fn names_v0(word: u32) -> Option<Volume> {
        let rd = word & 0x1F;
        let rn = word >> 5 & 0x1F;
        let rm = word >> 16 & 0x1F;
        // mov vD.16b, v0.16b (orr vD.16b, v0.16b, v0.16b)
        let vector_copy = word & 0xFFFF_FFE0 == 0x4EA0_1C00;
        // fmov sD, s0 / fmov dD, d0
        let scalar_copy = word & 0xFFFF_FFE0 == 0x1E20_4000 || word & 0xFFFF_FFE0 == 0x1E60_4000;
        if (vector_copy || scalar_copy) && rd != 0 {
            return Some(Volume::Saved);
        }
        // Loads and stores of SIMD and floating-point registers: bits 27 and 26
        // set, bit 25 clear.
        if word & 0x0E00_0000 == 0x0C00_0000 {
            let pair = word >> 27 & 0x7 == 0x5;
            let rt2 = word >> 10 & 0x1F;
            if rd != 0 && !(pair && rt2 == 0) {
                return None;
            }
            let load = word >> 22 & 1 == 1;
            return Some(if load {
                Volume::Clobbered
            } else {
                Volume::Saved
            });
        }
        // Floating-point and SIMD data processing: bits 27..25 all set.
        if word >> 25 & 0x7 == 0x7 && (rd == 0 || rn == 0 || rm == 0) {
            return Some(Volume::Clobbered);
        }
        None
    }

    /// Whether `word` leaves the straight line: a branch, call or return.
    fn leaves(word: u32) -> bool {
        // b, bl
        word & 0x7C00_0000 == 0x1400_0000
            // br, blr, ret and their authenticated forms
            || word & 0xFE00_0000 == 0xD600_0000
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn code(words: &[u32]) -> Vec<u8> {
            words.iter().flat_map(|w| w.to_le_bytes()).collect()
        }

        /// The macOS 2.0.101321 player's head, at 0x104bd9ed0: the frame's
        /// `stp d9, d8` names no `v0`, and `mov v8.16b, v0.16b` saves it.
        #[test]
        fn the_player_saves_the_volume() {
            let head = [
                0xD103_83FF, // sub sp, sp, #0xe0
                0x6D0A_23E9, // stp d9, d8, [sp, #0xa0]
                0xAA02_03F6, // mov x22, x2
                0x3600_0403, // tbz w3, #0, .+0x80
                0x4EA0_1C08, // mov v8.16b, v0.16b
            ];
            assert!(volume(&code(&head)) == Volume::Saved);
        }

        /// Its thunk, at 0x104bd9d14, passes the volume on.
        #[test]
        fn the_thunk_leaves_the_volume() {
            let thunk = [0xD280_0004, 0x5280_0006, 0x1400_006D];
            assert!(volume(&code(&thunk)) == Volume::Untouched);
        }

        #[test]
        fn loading_or_computing_into_v0_clobbers_it() {
            // ldr s0, [x20, #0x38]
            assert!(volume(&code(&[0xBD40_3A80])) == Volume::Clobbered);
            // fmul s0, s0, s1
            assert!(volume(&code(&[0x1E21_0800])) == Volume::Clobbered);
            // str s0, [sp, #0x80]
            assert!(volume(&code(&[0xBD00_83E0])) == Volume::Saved);
        }

        #[test]
        fn a_call_ends_the_scan() {
            // bl, then a mov v8.16b, v0.16b the call already clobbered
            assert!(volume(&code(&[0x9400_0010, 0x4EA0_1C08])) == Volume::Untouched);
        }
    }
}

mod x86 {
    use iced_x86::{Decoder, DecoderOptions, Mnemonic, OpKind, Register};

    use super::{HEAD, Volume, volume_register};
    use crate::index::{Func, Index};

    pub(super) fn volume(ix: &Index<'_>, func: &Func<'_>) -> Volume {
        let Some(code) = ix.image.read(func.start, func.size()) else {
            return Volume::Clobbered;
        };
        let register = Register::XMM0 + u32::from(volume_register(ix.isa));
        let mut decoder = Decoder::with_ip(64, code, func.start as u64, DecoderOptions::NONE);
        for _ in 0..HEAD {
            if !decoder.can_decode() {
                break;
            }
            let insn = decoder.decode();
            if insn.is_invalid() {
                return Volume::Clobbered;
            }
            let names =
                |op: u32| insn.op_kind(op) == OpKind::Register && insn.op_register(op) == register;
            if !(0..insn.op_count()).any(names) {
                continue;
            }
            let moves = matches!(
                insn.mnemonic(),
                Mnemonic::Movaps | Mnemonic::Movups | Mnemonic::Movss
            );
            return if moves && !names(0) {
                Volume::Saved
            } else {
                Volume::Clobbered
            };
        }
        Volume::Untouched
    }
}
