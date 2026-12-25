use ironrdp_pdu::utils::SplitTo as _;

pub fn encode(buffer: &mut [i16], temp_buffer: &mut [i16]) {
    encode_block::<32>(&mut *buffer, temp_buffer);
    encode_block::<16>(&mut buffer[3072..], temp_buffer);
    encode_block::<8>(&mut buffer[3840..], temp_buffer);
}

fn encode_block<const SUBBAND_WIDTH: usize>(buffer: &mut [i16], temp_buffer: &mut [i16]) {
    dwt_vertical::<SUBBAND_WIDTH>(buffer, temp_buffer);
    dwt_horizontal::<SUBBAND_WIDTH>(buffer, temp_buffer);
}

// DWT in vertical direction, results in 2 sub-bands in L, H order in tmp buffer dwt.
fn dwt_vertical<const SUBBAND_WIDTH: usize>(buffer: &[i16], dwt: &mut [i16]) {
    let total_width = SUBBAND_WIDTH * 2;

    for x in 0..total_width {
        for n in 0..SUBBAND_WIDTH {
            let y = n * 2;
            let l_index = n * total_width + x;
            let h_index = l_index + SUBBAND_WIDTH * total_width;
            let src_index = y * total_width + x;

            dwt[h_index] = i32_to_i16_possible_truncation(
                (i32::from(buffer[src_index + total_width])
                    - ((i32::from(buffer[src_index])
                        + i32::from(buffer[src_index + if n < SUBBAND_WIDTH - 1 { 2 * total_width } else { 0 }]))
                        >> 1))
                    >> 1,
            );
            dwt[l_index] = i32_to_i16_possible_truncation(
                i32::from(buffer[src_index])
                    + if n == 0 {
                        i32::from(dwt[h_index])
                    } else {
                        (i32::from(dwt[h_index - total_width]) + i32::from(dwt[h_index])) >> 1
                    },
            );
        }
    }
}

// DWT in horizontal direction, results in 4 sub-bands in HL(0), LH(1), HH(2),
// LL(3) order, stored in original buffer.
// The lower part L generates LL(3) and HL(0).
// The higher part H generates LH(1) and HH(2).
fn dwt_horizontal<const SUBBAND_WIDTH: usize>(mut buffer: &mut [i16], dwt: &[i16]) {
    let total_width = SUBBAND_WIDTH * 2;
    let squared_subband_width = SUBBAND_WIDTH.pow(2);

    let mut hl = buffer.split_to(squared_subband_width);
    let mut lh = buffer.split_to(squared_subband_width);
    let mut hh = buffer.split_to(squared_subband_width);
    let mut ll = buffer;
    let (mut l_src, mut h_src) = dwt.split_at(squared_subband_width * 2);

    for _ in 0..SUBBAND_WIDTH {
        // L
        for n in 0..SUBBAND_WIDTH {
            let x = n * 2;

            // HL
            hl[n] = i32_to_i16_possible_truncation(
                (i32::from(l_src[x + 1])
                    - ((i32::from(l_src[x]) + i32::from(l_src[if n < SUBBAND_WIDTH - 1 { x + 2 } else { x }])) >> 1))
                    >> 1,
            );
            // LL
            ll[n] = i32_to_i16_possible_truncation(
                i32::from(l_src[x])
                    + if n == 0 {
                        i32::from(hl[n])
                    } else {
                        (i32::from(hl[n - 1]) + i32::from(hl[n])) >> 1
                    },
            );
        }

        // H
        for n in 0..SUBBAND_WIDTH {
            let x = n * 2;

            // HH
            hh[n] = i32_to_i16_possible_truncation(
                (i32::from(h_src[x + 1])
                    - ((i32::from(h_src[x]) + i32::from(h_src[if n < SUBBAND_WIDTH - 1 { x + 2 } else { x }])) >> 1))
                    >> 1,
            );
            // LH
            lh[n] = i32_to_i16_possible_truncation(
                i32::from(h_src[x])
                    + if n == 0 {
                        i32::from(hh[n])
                    } else {
                        (i32::from(hh[n - 1]) + i32::from(hh[n])) >> 1
                    },
            );
        }

        hl = &mut hl[SUBBAND_WIDTH..];
        lh = &mut lh[SUBBAND_WIDTH..];
        hh = &mut hh[SUBBAND_WIDTH..];
        ll = &mut ll[SUBBAND_WIDTH..];

        l_src = &l_src[total_width..];
        h_src = &h_src[total_width..];
    }
}

pub fn decode(buffer: &mut [i16], temp_buffer: &mut [i16]) {
    decode_block::<8, 16>(&mut buffer[3840..], temp_buffer);
    decode_block::<16, 32>(&mut buffer[3072..], temp_buffer);
    decode_block::<32, 64>(&mut *buffer, temp_buffer);
}

fn decode_block<const SUBBAND_WIDTH: usize, const TOTAL_WIDTH: usize>(buffer: &mut [i16], temp_buffer: &mut [i16]) {
    inverse_horizontal::<SUBBAND_WIDTH, TOTAL_WIDTH>(buffer, temp_buffer);
    inverse_vertical::<SUBBAND_WIDTH, TOTAL_WIDTH>(buffer, temp_buffer);
}

// Portage Avash : les deux passes inverses travaillent par lignes entières de
// taille connue, ce que le compilateur vectorise. L'original descendait
// colonne par colonne, à raison d'un saut de ligne et d'un contrôle de bornes
// par coefficient. `reference` (tests) garde l'original, à l'octet près.

// Inverse DWT in horizontal direction, results in 2 sub-bands in L, H order in output buffer
// The 4 sub-bands are stored in HL(0), LH(1), HH(2), LL(3) order.
// The lower part L uses LL(3) and HL(0).
// The higher part H uses LH(1) and HH(2).
fn inverse_horizontal<const SUBBAND_WIDTH: usize, const TOTAL_WIDTH: usize>(
    mut buffer: &[i16],
    temp_buffer: &mut [i16],
) {
    let squared_subband_width = SUBBAND_WIDTH * SUBBAND_WIDTH;

    let hl = buffer.split_to(squared_subband_width);
    let lh = buffer.split_to(squared_subband_width);
    let hh = buffer.split_to(squared_subband_width);
    let ll = &buffer[..squared_subband_width];

    let (l_dst, h_dst) = temp_buffer.split_at_mut(squared_subband_width * 2);

    for (basses, hautes, dst) in [(ll, hl, l_dst), (lh, hh, h_dst)] {
        for ((basse, haute), dst) in basses
            .as_chunks::<SUBBAND_WIDTH>()
            .0
            .iter()
            .zip(hautes.as_chunks::<SUBBAND_WIDTH>().0)
            .zip(dst.as_chunks_mut::<TOTAL_WIDTH>().0)
        {
            ligne_inverse(basse, haute, dst);
        }
    }
}

/// Une ligne : les coefficients pairs d'abord, puis les impairs, qui en
/// dépendent, puis leur entrelacement.
fn ligne_inverse<const SUBBAND_WIDTH: usize, const TOTAL_WIDTH: usize>(
    basse: &[i16; SUBBAND_WIDTH],
    haute: &[i16; SUBBAND_WIDTH],
    dst: &mut [i16; TOTAL_WIDTH],
) {
    let mut pairs = [0i16; SUBBAND_WIDTH];
    let mut impairs = [0i16; SUBBAND_WIDTH];

    pairs[0] = pair(basse[0], haute[0], haute[0]);
    for ((pair_n, &basse_n), voisines) in pairs[1..].iter_mut().zip(&basse[1..]).zip(haute.windows(2)) {
        *pair_n = pair(basse_n, voisines[0], voisines[1]);
    }

    for ((impair_n, &haute_n), voisins) in impairs.iter_mut().zip(haute).zip(pairs.windows(2)) {
        *impair_n = impair(haute_n, voisins[0], voisins[1]);
    }
    let dernier = pairs[SUBBAND_WIDTH - 1];
    impairs[SUBBAND_WIDTH - 1] = impair(haute[SUBBAND_WIDTH - 1], dernier, dernier);

    for ((couple, &pair_n), &impair_n) in dst.as_chunks_mut::<2>().0.iter_mut().zip(&pairs).zip(&impairs) {
        *couple = [pair_n, impair_n];
    }
}

fn inverse_vertical<const SUBBAND_WIDTH: usize, const TOTAL_WIDTH: usize>(buffer: &mut [i16], temp_buffer: &[i16]) {
    let lignes = temp_buffer.as_chunks::<TOTAL_WIDTH>().0;
    let (basses, hautes) = lignes[..TOTAL_WIDTH].split_at(SUBBAND_WIDTH);
    let dst = &mut buffer.as_chunks_mut::<TOTAL_WIDTH>().0[..TOTAL_WIDTH];

    ligne_paire(&mut dst[0], &basses[0], &hautes[0], &hautes[0]);
    for n in 1..SUBBAND_WIDTH {
        // Les trois lignes de sortie touchées : la paire d'avant, l'impaire
        // qu'on en déduit, et la nouvelle paire.
        if let [avant, impaire, paire] = &mut dst[2 * n - 2..=2 * n] {
            ligne_paire(paire, &basses[n], &hautes[n - 1], &hautes[n]);
            ligne_impaire(impaire, &hautes[n - 1], avant, paire);
        }
    }
    if let [avant, impaire] = &mut dst[TOTAL_WIDTH - 2..] {
        ligne_impaire(impaire, &hautes[SUBBAND_WIDTH - 1], avant, avant);
    }
}

fn ligne_paire<const N: usize>(dst: &mut [i16; N], basse: &[i16; N], haute_avant: &[i16; N], haute: &[i16; N]) {
    for (((d, &b), &avant), &h) in dst.iter_mut().zip(basse).zip(haute_avant).zip(haute) {
        *d = pair(b, avant, h);
    }
}

fn ligne_impaire<const N: usize>(dst: &mut [i16; N], haute: &[i16; N], avant: &[i16; N], apres: &[i16; N]) {
    for (((d, &h), &av), &ap) in dst.iter_mut().zip(haute).zip(avant).zip(apres) {
        *d = impair(h, av, ap);
    }
}

/// Coefficient pair : la basse fréquence, moins la moyenne arrondie de ses
/// deux hautes voisines.
#[inline(always)]
fn pair(basse: i16, haute_avant: i16, haute: i16) -> i16 {
    i32_to_i16_possible_truncation(i32::from(basse) - ((i32::from(haute_avant) + i32::from(haute) + 1) >> 1))
}

/// Coefficient impair : le double de la haute fréquence, plus la moyenne de
/// ses deux voisins pairs.
#[inline(always)]
fn impair(haute: i16, avant: i16, apres: i16) -> i16 {
    i32_to_i16_possible_truncation(i32::from(haute << 1) + ((i32::from(avant) + i32::from(apres)) >> 1))
}

#[allow(clippy::as_conversions)]
#[allow(clippy::cast_possible_truncation)]
fn i32_to_i16_possible_truncation(value: i32) -> i16 {
    value as i16
}

/// Les passes inverses d'origine, colonne par colonne : la référence des tests.
#[cfg(test)]
mod reference {
    use ironrdp_pdu::utils::SplitTo as _;

    use super::i32_to_i16_possible_truncation;

    pub(super) fn decode(buffer: &mut [i16], temp_buffer: &mut [i16]) {
        decode_block(&mut buffer[3840..], temp_buffer, 8);
        decode_block(&mut buffer[3072..], temp_buffer, 16);
        decode_block(&mut *buffer, temp_buffer, 32);
    }

    fn decode_block(buffer: &mut [i16], temp_buffer: &mut [i16], subband_width: usize) {
        inverse_horizontal(buffer, temp_buffer, subband_width);
        inverse_vertical(buffer, temp_buffer, subband_width);
    }

    // Inverse DWT in horizontal direction, results in 2 sub-bands in L, H order in output buffer
    // The 4 sub-bands are stored in HL(0), LH(1), HH(2), LL(3) order.
    // The lower part L uses LL(3) and HL(0).
    // The higher part H uses LH(1) and HH(2).
    fn inverse_horizontal(mut buffer: &[i16], temp_buffer: &mut [i16], subband_width: usize) {
        let total_width = subband_width * 2;
        let squared_subband_width = subband_width.pow(2);

        let mut hl = buffer.split_to(squared_subband_width);
        let mut lh = buffer.split_to(squared_subband_width);
        let mut hh = buffer.split_to(squared_subband_width);
        let mut ll = buffer;

        let (mut l_dst, mut h_dst) = temp_buffer.split_at_mut(squared_subband_width * 2);

        for _ in 0..subband_width {
            // Even coefficients
            l_dst[0] =
                i32_to_i16_possible_truncation(i32::from(ll[0]) - ((i32::from(hl[0]) + i32::from(hl[0]) + 1) >> 1));
            h_dst[0] =
                i32_to_i16_possible_truncation(i32::from(lh[0]) - ((i32::from(hh[0]) + i32::from(hh[0]) + 1) >> 1));
            for n in 1..subband_width {
                let x = n * 2;
                l_dst[x] = i32_to_i16_possible_truncation(
                    i32::from(ll[n]) - ((i32::from(hl[n - 1]) + i32::from(hl[n]) + 1) >> 1),
                );
                h_dst[x] = i32_to_i16_possible_truncation(
                    i32::from(lh[n]) - ((i32::from(hh[n - 1]) + i32::from(hh[n]) + 1) >> 1),
                );
            }

            // Odd coefficients
            for n in 0..subband_width - 1 {
                let x = n * 2;
                l_dst[x + 1] = i32_to_i16_possible_truncation(
                    i32::from(hl[n] << 1) + ((i32::from(l_dst[x]) + i32::from(l_dst[x + 2])) >> 1),
                );
                h_dst[x + 1] = i32_to_i16_possible_truncation(
                    i32::from(hh[n] << 1) + ((i32::from(h_dst[x]) + i32::from(h_dst[x + 2])) >> 1),
                );
            }
            let n = subband_width - 1;
            let x = n * 2;
            l_dst[x + 1] = i32_to_i16_possible_truncation(i32::from(hl[n] << 1) + i32::from(l_dst[x]));
            h_dst[x + 1] = i32_to_i16_possible_truncation(i32::from(hh[n] << 1) + i32::from(h_dst[x]));

            hl = &hl[subband_width..];
            lh = &lh[subband_width..];
            hh = &hh[subband_width..];
            ll = &ll[subband_width..];

            l_dst = &mut l_dst[total_width..];
            h_dst = &mut h_dst[total_width..];
        }
    }

    fn inverse_vertical(mut buffer: &mut [i16], mut temp_buffer: &[i16], subband_width: usize) {
        let total_width = subband_width * 2;

        for _ in 0..total_width {
            buffer[0] = i32_to_i16_possible_truncation(
                i32::from(temp_buffer[0]) - ((i32::from(temp_buffer[subband_width * total_width]) * 2 + 1) >> 1),
            );

            let mut l = temp_buffer;
            let mut lh = &temp_buffer[(subband_width - 1) * total_width..];
            let mut h = &temp_buffer[subband_width * total_width..];
            let mut dst = &mut *buffer;

            for _ in 1..subband_width {
                l = &l[total_width..];
                lh = &lh[total_width..];
                h = &h[total_width..];

                // Even coefficients
                dst[2 * total_width] =
                    i32_to_i16_possible_truncation(i32::from(l[0]) - ((i32::from(lh[0]) + i32::from(h[0]) + 1) >> 1));

                // Odd coefficients
                dst[total_width] = i32_to_i16_possible_truncation(
                    i32::from(lh[0] << 1) + ((i32::from(dst[0]) + i32::from(dst[2 * total_width])) >> 1),
                );

                dst = &mut dst[2 * total_width..];
            }

            dst[total_width] = i32_to_i16_possible_truncation(
                i32::from(lh[total_width] << 1) + ((i32::from(dst[0]) + i32::from(dst[0])) >> 1),
            );

            temp_buffer = &temp_buffer[1..];
            buffer = &mut buffer[1..];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{decode, reference};

    /// Les passes par lignes rendent les octets exacts de l'original, sur des
    /// coefficients ordinaires comme sur toute l'étendue d'un i16, que seul un
    /// flux hostile atteint.
    #[test]
    fn les_passes_par_lignes_rendent_l_original() {
        let mut graine = 0x2222_4444_6666_8888_u64;
        let mut hasard = || {
            graine ^= graine >> 12;
            graine ^= graine << 25;
            graine ^= graine >> 27;
            graine.wrapping_mul(0x2545_F491_4F6C_DD1D).to_le_bytes()
        };
        for tour in 0..600 {
            let mut attendu: Vec<i16> = (0..4096)
                .map(|_| {
                    let o = hasard();
                    let v = i16::from_le_bytes([o[6], o[7]]);
                    match tour % 4 {
                        0 => v >> 6,
                        1 => v,
                        2 => [i16::MIN, i16::MAX, 0, -1][usize::from(o[5] % 4)],
                        _ => {
                            if o[5] < 230 {
                                0
                            } else {
                                v >> 4
                            }
                        }
                    }
                })
                .collect();
            let mut obtenu = attendu.clone();
            // Un tampon temporaire déjà sali ne doit rien changer.
            let (mut t1, mut t2) = (vec![7i16; 4096], vec![-9i16; 4096]);
            reference::decode(&mut attendu, &mut t1);
            decode(&mut obtenu, &mut t2);
            assert_eq!(obtenu, attendu, "tour {tour}");
        }
    }
}
