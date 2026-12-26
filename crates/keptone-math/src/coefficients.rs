// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//
// Written by scripts/taylor.py; do not edit.

//! The coefficients of the Taylor polynomials in binary64, a leading one that has to be
//! more exact the sum of two, with an upper bound of each polynomial's relative error over
//! its interval, its coefficients as they are; and π as the sum of two.

// sinc u - 1 on |u| < 2^-6: u^2 (c2 + c4 u^2 + ... + c12 u^10).
// Relative error ≤ 7.5e-21.
/// The coefficient of power 2.
pub(crate) const SINC_TAYLOR_2: f64 = f64::from_bits(0xbffa_51a6_6253_07d3); // -0x1.a51a6625307d3p0
/// The coefficient of power 4.
pub(crate) const SINC_TAYLOR_4: f64 = f64::from_bits(0x3fe9_f9cb_402b_c46c); // 0x1.9f9cb402bc46cp-1
/// The coefficient of power 6.
pub(crate) const SINC_TAYLOR_6: f64 = f64::from_bits(0xbfc8_6a8e_4720_db67); // -0x1.86a8e4720db67p-3
/// The coefficient of power 8.
pub(crate) const SINC_TAYLOR_8: f64 = f64::from_bits(0x3f9a_c680_5cf3_50a6); // 0x1.ac6805cf350a6p-6
/// The coefficient of power 10.
pub(crate) const SINC_TAYLOR_10: f64 = f64::from_bits(0xbf63_3816_aa46_07ab); // -0x1.33816aa4607abp-9
/// The coefficient of power 12.
pub(crate) const SINC_TAYLOR_12: f64 = f64::from_bits(0x3f23_7471_9fab_3915); // 0x1.374719fab3915p-13

// (2 pi t - sin 2 pi t)/t^3 on |t| <= 1/4: c0 + c2 t^2 + ... + c20 t^20.
// Relative error ≤ 4.8e-18.
/// The coefficient of power 0, high part.
pub(crate) const KEPLER_0_HI: f64 = f64::from_bits(0x4044_abbc_e625_be53); // 0x1.4abbce625be53p5
/// The coefficient of power 0, low part.
pub(crate) const KEPLER_0_LO: f64 = f64::from_bits(0xbce0_5511_c684_76a8); // -0x1.05511c68476a8p-49
/// The coefficient of power 2.
pub(crate) const KEPLER_2: f64 = f64::from_bits(0xc054_66bc_6775_aae2); // -0x1.466bc6775aae2p6
/// The coefficient of power 4.
pub(crate) const KEPLER_4: f64 = f64::from_bits(0x4053_2d2c_ce62_bd86); // 0x1.32d2cce62bd86p6
/// The coefficient of power 6.
pub(crate) const KEPLER_6: f64 = f64::from_bits(0xc045_0783_487e_e782); // -0x1.50783487ee782p5
/// The coefficient of power 8.
pub(crate) const KEPLER_8: f64 = f64::from_bits(0x402e_3074_fde8_871f); // 0x1.e3074fde8871fp3
/// The coefficient of power 10.
pub(crate) const KEPLER_10: f64 = f64::from_bits(0xc00e_8f43_4d01_8d63); // -0x1.e8f434d018d63p1
/// The coefficient of power 12.
pub(crate) const KEPLER_12: f64 = f64::from_bits(0x3fe6_fadb_9f15_5744); // 0x1.6fadb9f155744p-1
/// The coefficient of power 14.
pub(crate) const KEPLER_14: f64 = f64::from_bits(0xbfba_aec3_2af9_3359); // -0x1.aaec32af93359p-4
/// The coefficient of power 16.
pub(crate) const KEPLER_16: f64 = f64::from_bits(0x3f88_a404_211f_9547); // 0x1.8a404211f9547p-7
/// The coefficient of power 18.
pub(crate) const KEPLER_18: f64 = f64::from_bits(0xbf52_8770_20d5_2cf0); // -0x1.2877020d52cfp-10
/// The coefficient of power 20.
pub(crate) const KEPLER_20: f64 = f64::from_bits(0x3f17_215f_879e_1ac9); // 0x1.7215f879e1ac9p-14

// π.
/// π, high part.
pub(crate) const PI_HI: f64 = f64::from_bits(0x4009_21fb_5444_2d18); // 0x1.921fb54442d18p1
/// π, low part.
pub(crate) const PI_LO: f64 = f64::from_bits(0x3ca1_a626_3314_5c07); // 0x1.1a62633145c07p-53
