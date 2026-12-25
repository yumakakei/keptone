// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//
// Written by scripts/panel_rule.py with mpmath; do not edit.

//! The rule of the output's panels, as [`crate::panel`] takes it: the 32
//! Gauss–Legendre nodes on [0, 1] and their weights, every one the binary64
//! nearest to its value.

/// The nodes on [0, 1], ascending.
pub(crate) static NODES: [f64; 32] = [
    f64::from_bits(0x3f56_6a18_fbf6_4a0f),
    f64::from_bits(0x3f7d_77b6_3ad0_c91b),
    f64::from_bits(0x3f92_0aae_7fac_455a),
    f64::from_bits(0x3fa0_a9fe_d304_05ee),
    f64::from_bits(0x3faa_8ab2_5d45_9a36),
    f64::from_bits(0x3fb3_47ec_0a5e_57b4),
    f64::from_bits(0x3fba_4e5a_df8e_d0eb),
    f64::from_bits(0x3fc1_23ed_9c52_d88d),
    f64::from_bits(0x3fc5_90ae_c76f_00ed),
    f64::from_bits(0x3fca_62dd_72d3_a6b8),
    f64::from_bits(0x3fcf_8ef3_af32_9ac5),
    f64::from_bits(0x3fd2_844a_541c_8387),
    f64::from_bits(0x3fd5_6155_18d4_2105),
    f64::from_bits(0x3fd8_57c2_0798_fdad),
    f64::from_bits(0x3fdb_607c_563a_0372),
    f64::from_bits(0x3fde_7443_7b77_33b6),
    f64::from_bits(0x3fe0_c5de_4244_6625),
    f64::from_bits(0x3fe2_4fc1_d4e2_fe47),
    f64::from_bits(0x3fe3_d41e_fc33_8129),
    f64::from_bits(0x3fe5_4f55_7395_ef7d),
    f64::from_bits(0x3fe6_bdda_d5f1_be3c),
    f64::from_bits(0x3fe8_1c43_1433_594f),
    f64::from_bits(0x3fe9_6748_a34b_1652),
    f64::from_bits(0x3fea_9bd4_4e24_3fc5),
    f64::from_bits(0x3feb_b704_98eb_49dd),
    f64::from_bits(0x3fec_b634_a40e_25e3),
    f64::from_bits(0x3fed_9702_7eb4_3509),
    f64::from_bits(0x3fee_5754_da2b_a65d),
    f64::from_bits(0x3fee_f560_12cf_bfa1),
    f64::from_bits(0x3fef_6faa_8c02_9dd5),
    f64::from_bits(0x3fef_c510_938a_5e6e),
    f64::from_bits(0x3fef_f4ca_f382_04db),
];

/// What the binary64 of each node leaves of it.
pub(crate) static RESTS: [f64; 32] = [
    f64::from_bits(0xbbf9_994c_ffe3_cee9),
    f64::from_bits(0xbc14_017c_7ce6_81db),
    f64::from_bits(0x3c1b_8821_6577_cece),
    f64::from_bits(0x3c48_b1e5_acd1_44f0),
    f64::from_bits(0xbc47_3945_c1e9_aed1),
    f64::from_bits(0x3c05_e7f0_54d3_c6c6),
    f64::from_bits(0x3c4d_4220_fbc4_e602),
    f64::from_bits(0xbc6c_58c5_da00_3d8a),
    f64::from_bits(0xbc6c_e483_6563_5b1e),
    f64::from_bits(0xbc6c_8886_bbdc_f3de),
    f64::from_bits(0x3c6c_b5eb_2bba_7d50),
    f64::from_bits(0x3c78_b262_3ca4_4b90),
    f64::from_bits(0x3c63_f8b4_0a1a_6a0d),
    f64::from_bits(0x3c64_9fc8_4bb2_c19d),
    f64::from_bits(0x3c69_33aa_c535_997c),
    f64::from_bits(0x3c7c_9fbb_7e13_ad9a),
    f64::from_bits(0xbc7c_9fbb_7e13_ad9a),
    f64::from_bits(0xbc69_33aa_c535_997c),
    f64::from_bits(0x3c8a_d80d_ed13_4f99),
    f64::from_bits(0x3c8b_01d2_fd79_657d),
    f64::from_bits(0x3c83_a6ce_e1ad_da38),
    f64::from_bits(0xbc87_2d7a_caee_9f54),
    f64::from_bits(0x3c6c_8886_bbdc_f3de),
    f64::from_bits(0xbc71_8dbe_4d4e_5271),
    f64::from_bits(0xbc71_d39d_12ff_e13b),
    f64::from_bits(0xbc89_d422_0fbc_4e60),
    f64::from_bits(0x3c8f_ea18_0fab_2c39),
    f64::from_bits(0xbc86_8c6b_a3e1_6513),
    f64::from_bits(0x3c69_d386_94cb_aec4),
    f64::from_bits(0x3c77_91df_7a6a_20c5),
    f64::from_bits(0xbc7a_affa_0e0c_65f9),
    f64::from_bits(0xbc4d_3335_9800_e189),
];

/// The weights, whose exact values sum to 1.
pub(crate) static WEIGHTS: [f64; 32] = [
    f64::from_bits(0x3f6c_bf8b_c743_cc5c),
    f64::from_bits(0x3f80_aa3c_2486_96c9),
    f64::from_bits(0x3f8a_0060_a853_1ffa),
    f64::from_bits(0x3f91_8c58_00a3_55d9),
    f64::from_bits(0x3f95_ee96_3a33_5495),
    f64::from_bits(0x3f9a_1c6a_e961_fbfa),
    f64::from_bits(0x3f9e_0bd7_6c92_4981),
    f64::from_bits(0x3fa0_d9b9_a62c_ac10),
    f64::from_bits(0x3fa2_8541_03b3_5e0c),
    f64::from_bits(0x3fa4_0483_e126_fd14),
    f64::from_bits(0x3fa5_53ee_25eb_ebc6),
    f64::from_bits(0x3fa6_705e_18e1_3ed1),
    f64::from_bits(0x3fa7_572b_db3f_6e51),
    f64::from_bits(0x3fa8_062f_c0f6_fef9),
    f64::from_bits(0x3fa8_7bc7_76f8_c6d7),
    f64::from_bits(0x3fa8_b6d9_eaec_77ad),
    f64::from_bits(0x3fa8_b6d9_eaec_77ad),
    f64::from_bits(0x3fa8_7bc7_76f8_c6d7),
    f64::from_bits(0x3fa8_062f_c0f6_fef9),
    f64::from_bits(0x3fa7_572b_db3f_6e51),
    f64::from_bits(0x3fa6_705e_18e1_3ed1),
    f64::from_bits(0x3fa5_53ee_25eb_ebc6),
    f64::from_bits(0x3fa4_0483_e126_fd14),
    f64::from_bits(0x3fa2_8541_03b3_5e0c),
    f64::from_bits(0x3fa0_d9b9_a62c_ac10),
    f64::from_bits(0x3f9e_0bd7_6c92_4981),
    f64::from_bits(0x3f9a_1c6a_e961_fbfa),
    f64::from_bits(0x3f95_ee96_3a33_5495),
    f64::from_bits(0x3f91_8c58_00a3_55d9),
    f64::from_bits(0x3f8a_0060_a853_1ffa),
    f64::from_bits(0x3f80_aa3c_2486_96c9),
    f64::from_bits(0x3f6c_bf8b_c743_cc5c),
];
