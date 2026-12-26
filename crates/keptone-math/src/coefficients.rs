// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//
// Written by scripts/minimax.py from scripts/minimax.sollya; do not edit.
// The bounds are those of Sollya 8.0.

//! The coefficients of the polynomials, as Sollya's fpminimax designed them in
//! binary64, the leading one or two of each a double-double (high and low
//! parts), and the error of each polynomial, with its coefficients as they are,
//! as Sollya's supnorm certified it: an upper bound over the whole interval.

// sin 2 pi t on |t| <= 1/8, odd: t (c1 + c3 t^2 + ... + c15 t^14).
// Certified relative error ≤ 7.05e-20 (7.04532152060832100422602250130998946531235560541972517967224e-20).
/// The coefficient of power 1, high part.
pub(crate) const SIN_2PI_1_HI: f64 = f64::from_bits(0x4019_21fb_5444_2d18); // 0x1.921fb54442d18p2
/// The coefficient of power 1, low part.
pub(crate) const SIN_2PI_1_LO: f64 = f64::from_bits(0x3cb1_ae50_a6ee_fce5); // 0x1.1ae50a6eefce5p-52
/// The coefficient of power 3.
pub(crate) const SIN_2PI_3: f64 = f64::from_bits(0xc044_abbc_e625_be53); // -0x1.4abbce625be53p5
/// The coefficient of power 5.
pub(crate) const SIN_2PI_5: f64 = f64::from_bits(0x4054_66bc_6775_ab46); // 0x1.466bc6775ab46p6
/// The coefficient of power 7.
pub(crate) const SIN_2PI_7: f64 = f64::from_bits(0xc053_2d2c_ce63_37ea); // -0x1.32d2cce6337eap6
/// The coefficient of power 9.
pub(crate) const SIN_2PI_9: f64 = f64::from_bits(0x4045_0783_490f_1be5); // 0x1.50783490f1be5p5
/// The coefficient of power 11.
pub(crate) const SIN_2PI_11: f64 = f64::from_bits(0xc02e_3075_a501_9d1d); // -0x1.e3075a5019d1dp3
/// The coefficient of power 13.
pub(crate) const SIN_2PI_13: f64 = f64::from_bits(0x400e_8f90_2029_18b1); // 0x1.e8f90202918b1p1
/// The coefficient of power 15.
pub(crate) const SIN_2PI_15: f64 = f64::from_bits(0xbfe6_f1cc_0b35_b05c); // -0x1.6f1cc0b35b05cp-1

// cos 2 pi t - 1 on |t| <= 1/8, even: t^2 (c2 + c4 t^2 + ... + c16 t^14).
// Certified relative error ≤ 5.09e-20 (5.089953471120767004441160950498068693548248120350763201713562e-20).
/// The coefficient of power 2, high part.
pub(crate) const COS_2PI_2_HI: f64 = f64::from_bits(0xc033_bd3c_c9be_45de); // -0x1.3bd3cc9be45dep4
/// The coefficient of power 2, low part.
pub(crate) const COS_2PI_2_LO: f64 = f64::from_bits(0xbcd6_9759_3c4f_07e9); // -0x1.697593c4f07e9p-50
/// The coefficient of power 4.
pub(crate) const COS_2PI_4: f64 = f64::from_bits(0x4050_3c1f_081b_5ac4); // 0x1.03c1f081b5ac4p6
/// The coefficient of power 6.
pub(crate) const COS_2PI_6: f64 = f64::from_bits(0xc055_5d3c_7e3c_c0ee); // -0x1.55d3c7e3cc0eep6
/// The coefficient of power 8.
pub(crate) const COS_2PI_8: f64 = f64::from_bits(0x404e_1f50_6894_2cba); // 0x1.e1f5068942cbap5
/// The coefficient of power 10.
pub(crate) const COS_2PI_10: f64 = f64::from_bits(0xc03a_6d1f_2d3a_7f65); // -0x1.a6d1f2d3a7f65p4
/// The coefficient of power 12.
pub(crate) const COS_2PI_12: f64 = f64::from_bits(0x401f_9d3c_c168_270e); // 0x1.f9d3cc168270ep2
/// The coefficient of power 14.
pub(crate) const COS_2PI_14: f64 = f64::from_bits(0xbffb_70d9_a2a6_3945); // -0x1.b70d9a2a63945p0
/// The coefficient of power 16.
pub(crate) const COS_2PI_16: f64 = f64::from_bits(0x3fd2_b354_4830_4372); // 0x1.2b35448304372p-2

// sinc u - 1 on |u| < 2^-6, the Taylor polynomial: u^2 (c2 + c4 u^2 + ... + c12 u^10).
// Certified relative error ≤ 7.43e-21 (7.42437574384103882213010354787496858364193030865862965583801e-21).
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

// (2 pi t - sin 2 pi t)/t^3 on |t| <= 1/4, the Taylor polynomial: c0 + c2 t^2 + ... + c20 t^20.
// Certified relative error ≤ 3.96e-18 (3.957119140300070908307199235576234741529333405196666717529297e-18).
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
/// The coefficient of power 0, high part.
pub(crate) const PI_0_HI: f64 = f64::from_bits(0x4009_21fb_5444_2d18); // 0x1.921fb54442d18p1
/// The coefficient of power 0, low part.
pub(crate) const PI_0_LO: f64 = f64::from_bits(0x3ca1_a626_3314_5c07); // 0x1.1a62633145c07p-53
