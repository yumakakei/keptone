// SPDX-FileCopyrightText: 2026 Yuma Kakei <yumasansansan@gmail.com>
// SPDX-License-Identifier: AGPL-3.0-or-later
//
// This file is part of Keptone. The SPDX lines name its copyright holder and its
// license, in the machine-readable form of the REUSE specification: the GNU
// Affero General Public License, version 3 or any later version
// (LICENSES/AGPL-3.0-or-later.txt).
//
// Written by scripts/gauss_legendre.py with mpmath; do not edit.

//! The n-point Gauss–Legendre rules on [0, 1] for n from 3 to 16, as
//! [`crate::quadrature`] takes them: each rule's nodes in ascending order and
//! its weights, every one the binary64 nearest to its value, and the
//! reciprocal of the constant of its truncation, (2n + 1)((2n)!)³/(n!)⁴, the
//! binary64 nearest to it.

/// Each rule's nodes on [0, 1], ascending.
pub(crate) const NODES: [&[f64]; 14] = [
    // n = 3
    &[
        f64::from_bits(0x3fbc_da04_2f02_36e1), // 0x1.cda042f0236e1p-4
        f64::from_bits(0x3fe0_0000_0000_0000), // 0x1.0000000000000p-1
        f64::from_bits(0x3fec_64bf_7a1f_b924), // 0x1.c64bf7a1fb924p-1
    ],
    // n = 4
    &[
        f64::from_bits(0x3fb1_c649_0c27_19ec), // 0x1.1c6490c2719ecp-4
        f64::from_bits(0x3fd5_1ee0_1311_6102), // 0x1.51ee013116102p-2
        f64::from_bits(0x3fe5_708f_f677_4f7f), // 0x1.5708ff6774f7fp-1
        f64::from_bits(0x3fed_c736_de7b_1cc3), // 0x1.dc736de7b1cc3p-1
    ],
    // n = 5
    &[
        f64::from_bits(0x3fa8_0498_fd66_2cb6), // 0x1.80498fd662cb6p-5
        f64::from_bits(0x3fcd_89b8_04cc_91f6), // 0x1.d89b804cc91f6p-3
        f64::from_bits(0x3fe0_0000_0000_0000), // 0x1.0000000000000p-1
        f64::from_bits(0x3fe8_9d91_fecc_db82), // 0x1.89d91feccdb82p-1
        f64::from_bits(0x3fee_7fb6_7029_9d35), // 0x1.e7fb670299d35p-1
    ],
    // n = 6
    &[
        f64::from_bits(0x3fa1_49ad_8bfa_ff12), // 0x1.149ad8bfaff12p-5
        f64::from_bits(0x3fc5_aebe_d354_6d43), // 0x1.5aebed3546d43p-3
        f64::from_bits(0x3fd8_5d3b_4bf2_628f), // 0x1.85d3b4bf2628fp-2
        f64::from_bits(0x3fe3_d162_5a06_ceb9), // 0x1.3d1625a06ceb9p-1
        f64::from_bits(0x3fea_9450_4b2a_e4af), // 0x1.a94504b2ae4afp-1
        f64::from_bits(0x3fee_eb65_2740_500f), // 0x1.eeb652740500fp-1
    ],
    // n = 7
    &[
        f64::from_bits(0x3f9a_0e87_1839_dd6a), // 0x1.a0e871839dd6ap-6
        f64::from_bits(0x3fc0_8ac0_c838_bc54), // 0x1.08ac0c838bc54p-3
        f64::from_bits(0x3fd3_0351_0773_014f), // 0x1.303510773014fp-2
        f64::from_bits(0x3fe0_0000_0000_0000), // 0x1.0000000000000p-1
        f64::from_bits(0x3fe6_7e57_7c46_7f58), // 0x1.67e577c467f58p-1
        f64::from_bits(0x3feb_dd4f_cdf1_d0eb), // 0x1.bdd4fcdf1d0ebp-1
        f64::from_bits(0x3fef_2f8b_c73e_3115), // 0x1.f2f8bc73e3115p-1
    ],
    // n = 8
    &[
        f64::from_bits(0x3f94_54e3_4f53_3998), // 0x1.454e34f533998p-6
        f64::from_bits(0x3fba_06d5_36d8_2f88), // 0x1.a06d536d82f88p-4
        f64::from_bits(0x3fce_5dad_4f9a_f698), // 0x1.e5dad4f9af698p-3
        f64::from_bits(0x3fda_214d_ac30_e32f), // 0x1.a214dac30e32fp-2
        f64::from_bits(0x3fe2_ef59_29e7_8e69), // 0x1.2ef5929e78e69p-1
        f64::from_bits(0x3fe8_6894_ac19_425a), // 0x1.86894ac19425ap-1
        f64::from_bits(0x3fec_bf25_5924_fa0f), // 0x1.cbf255924fa0fp-1
        f64::from_bits(0x3fef_5d58_e585_6633), // 0x1.f5d58e5856633p-1
    ],
    // n = 9
    &[
        f64::from_bits(0x3f90_4d4d_140d_ef9f), // 0x1.04d4d140def9fp-6
        f64::from_bits(0x3fb4_fcee_c3cb_f59f), // 0x1.4fceec3cbf59fp-4
        f64::from_bits(0x3fc8_be85_bf10_04e7), // 0x1.8be85bf1004e7p-3
        f64::from_bits(0x3fd5_9fb7_48db_aacd), // 0x1.59fb748dbaacdp-2
        f64::from_bits(0x3fe0_0000_0000_0000), // 0x1.0000000000000p-1
        f64::from_bits(0x3fe5_3024_5b92_2a9a), // 0x1.530245b922a9ap-1
        f64::from_bits(0x3fe9_d05e_903b_fec6), // 0x1.9d05e903bfec6p-1
        f64::from_bits(0x3fed_6062_2786_814c), // 0x1.d60622786814cp-1
        f64::from_bits(0x3fef_7d95_975f_9083), // 0x1.f7d95975f9083p-1
    ],
    // n = 10
    &[
        f64::from_bits(0x3f8a_b83f_3aa1_a507), // 0x1.ab83f3aa1a507p-7
        f64::from_bits(0x3fb1_459a_858d_3435), // 0x1.1459a858d3435p-4
        f64::from_bits(0x3fc4_848d_bae4_3cd1), // 0x1.4848dbae43cd1p-3
        f64::from_bits(0x3fd2_219f_fb7f_4a92), // 0x1.2219ffb7f4a92p-2
        f64::from_bits(0x3fdb_3c6b_e1db_8762), // 0x1.b3c6be1db8762p-2
        f64::from_bits(0x3fe2_61ca_0f12_3c4f), // 0x1.261ca0f123c4fp-1
        f64::from_bits(0x3fe6_ef30_0240_5ab7), // 0x1.6ef3002405ab7p-1
        f64::from_bits(0x3fea_dedc_9146_f0cc), // 0x1.adedc9146f0ccp-1
        f64::from_bits(0x3fed_d74c_af4e_5979), // 0x1.dd74caf4e5979p-1
        f64::from_bits(0x3fef_951f_0315_796c), // 0x1.f951f0315796cp-1
    ],
    // n = 11
    &[
        f64::from_bits(0x3f86_4b3a_0502_c95a), // 0x1.64b3a0502c95ap-7
        f64::from_bits(0x3fac_e977_287d_c569), // 0x1.ce977287dc569p-5
        f64::from_bits(0x3fc1_4530_85bc_d76d), // 0x1.1453085bcd76dp-3
        f64::from_bits(0x3fce_c721_0764_e63e), // 0x1.ec7210764e63ep-3
        f64::from_bits(0x3fd7_5fe7_080a_5e9f), // 0x1.75fe7080a5e9fp-2
        f64::from_bits(0x3fe0_0000_0000_0000), // 0x1.0000000000000p-1
        f64::from_bits(0x3fe4_500c_7bfa_d0b0), // 0x1.4500c7bfad0b0p-1
        f64::from_bits(0x3fe8_4e37_be26_c671), // 0x1.84e37be26c671p-1
        f64::from_bits(0x3feb_aeb3_de90_ca25), // 0x1.baeb3de90ca25p-1
        f64::from_bits(0x3fee_3168_8d78_23a9), // 0x1.e31688d7823a9p-1
        f64::from_bits(0x3fef_a6d3_17eb_f4db), // 0x1.fa6d317ebf4dbp-1
    ],
    // n = 12
    &[
        f64::from_bits(0x3f82_e1c4_e37a_2fde), // 0x1.2e1c4e37a2fdep-7
        f64::from_bits(0x3fa8_8bc5_8023_ba64), // 0x1.88bc58023ba64p-5
        f64::from_bits(0x3fbd_73d4_449d_c328), // 0x1.d73d4449dc328p-4
        f64::from_bits(0x3fca_6961_f47f_100f), // 0x1.a6961f47f100fp-3
        f64::from_bits(0x3fd4_3ab9_6fab_a731), // 0x1.43ab96faba731p-2
        f64::from_bits(0x3fdb_fe16_81c2_73c7), // 0x1.bfe1681c273c7p-2
        f64::from_bits(0x3fe2_00f4_bf1e_c61d), // 0x1.200f4bf1ec61dp-1
        f64::from_bits(0x3fe5_e2a3_482a_2c67), // 0x1.5e2a3482a2c67p-1
        f64::from_bits(0x3fe9_65a7_82e0_3bfc), // 0x1.965a782e03bfcp-1
        f64::from_bits(0x3fec_5185_776c_479b), // 0x1.c5185776c479bp-1
        f64::from_bits(0x3fee_7743_a7fd_c45a), // 0x1.e7743a7fdc45ap-1
        f64::from_bits(0x3fef_b478_ec72_1741), // 0x1.fb478ec721741p-1
    ],
    // n = 13
    &[
        f64::from_bits(0x3f80_3251_3ad3_3c7c), // 0x1.032513ad33c7cp-7
        f64::from_bits(0x3fa5_1845_7479_b10d), // 0x1.518457479b10dp-5
        f64::from_bits(0x3fb9_65e3_9d8e_1ebf), // 0x1.965e39d8e1ebfp-4
        f64::from_bits(0x3fc6_e3bf_989f_c73e), // 0x1.6e3bf989fc73ep-3
        f64::from_bits(0x3fd1_a5f2_87b9_c5c3), // 0x1.1a5f287b9c5c3p-2
        f64::from_bits(0x3fd8_a015_e1bc_34ee), // 0x1.8a015e1bc34eep-2
        f64::from_bits(0x3fe0_0000_0000_0000), // 0x1.0000000000000p-1
        f64::from_bits(0x3fe3_aff5_0f21_e589), // 0x1.3aff50f21e589p-1
        f64::from_bits(0x3fe7_2d06_bc23_1d1f), // 0x1.72d06bc231d1fp-1
        f64::from_bits(0x3fea_4710_19d8_0e30), // 0x1.a471019d80e30p-1
        f64::from_bits(0x3fec_d343_8c4e_3c28), // 0x1.cd3438c4e3c28p-1
        f64::from_bits(0x3fee_ae7b_a8b8_64ef), // 0x1.eae7ba8b864efp-1
        f64::from_bits(0x3fef_bf36_bb14_b30e), // 0x1.fbf36bb14b30ep-1
    ],
    // n = 14
    &[
        f64::from_bits(0x3f7c_173c_0895_3d32), // 0x1.c173c08953d32p-8
        f64::from_bits(0x3fa2_5217_6a33_0b08), // 0x1.252176a330b08p-5
        f64::from_bits(0x3fb6_1e44_6e48_98f1), // 0x1.61e446e4898f1p-4
        f64::from_bits(0x3fc4_0364_9ec3_e6ee), // 0x1.403649ec3e6eep-3
        f64::from_bits(0x3fcf_062a_9562_1ed4), // 0x1.f062a95621ed4p-3
        f64::from_bits(0x3fd5_c9d4_db76_947f), // 0x1.5c9d4db76947fp-2
        f64::from_bits(0x3fdc_8ad0_5924_312a), // 0x1.c8ad05924312ap-2
        f64::from_bits(0x3fe1_ba97_d36d_e76b), // 0x1.1ba97d36de76bp-1
        f64::from_bits(0x3fe5_1b15_9244_b5c1), // 0x1.51b159244b5c1p-1
        f64::from_bits(0x3fe8_3e75_5aa7_784b), // 0x1.83e755aa7784bp-1
        f64::from_bits(0x3fea_ff26_d84f_0644), // 0x1.aff26d84f0644p-1
        f64::from_bits(0x3fed_3c37_7236_ece2), // 0x1.d3c377236ece2p-1
        f64::from_bits(0x3fee_dade_895c_cf4f), // 0x1.edade895ccf4fp-1
        f64::from_bits(0x3fef_c7d1_87ee_d586), // 0x1.fc7d187eed586p-1
    ],
    // n = 15
    &[
        f64::from_bits(0x3f78_9760_f346_4be3), // 0x1.89760f3464be3p-8
        f64::from_bits(0x3fa0_0ed9_d83a_5dc3), // 0x1.00ed9d83a5dc3p-5
        f64::from_bits(0x3fb3_6df7_7800_0a74), // 0x1.36df778000a74p-4
        f64::from_bits(0x3fc1_a323_cfca_9878), // 0x1.1a323cfca9878p-3
        f64::from_bits(0x3fcb_7531_21ee_18b8), // 0x1.b753121ee18b8p-3
        f64::from_bits(0x3fd3_631c_b6d4_14a5), // 0x1.3631cb6d414a5p-2
        f64::from_bits(0x3fd9_8fd1_6744_3ed3), // 0x1.98fd167443ed3p-2
        f64::from_bits(0x3fe0_0000_0000_0000), // 0x1.0000000000000p-1
        f64::from_bits(0x3fe3_3817_4c5d_e097), // 0x1.338174c5de097p-1
        f64::from_bits(0x3fe6_4e71_a495_f5ad), // 0x1.64e71a495f5adp-1
        f64::from_bits(0x3fe9_22b3_b784_79d2), // 0x1.922b3b78479d2p-1
        f64::from_bits(0x3feb_9737_0c0d_59e2), // 0x1.b97370c0d59e2p-1
        f64::from_bits(0x3fed_9241_10ff_feb2), // 0x1.d924110fffeb2p-1
        f64::from_bits(0x3fee_ff12_627c_5a24), // 0x1.eff12627c5a24p-1
        f64::from_bits(0x3fef_ced1_3e19_7368), // 0x1.fced13e197368p-1
    ],
    // n = 16
    &[
        f64::from_bits(0x3f75_b4f6_6ca1_e083), // 0x1.5b4f66ca1e083p-8
        f64::from_bits(0x3f9c_60a9_9e90_6503), // 0x1.c60a99e906503p-6
        f64::from_bits(0x3fb1_32ff_2bac_6df4), // 0x1.132ff2bac6df4p-4
        f64::from_bits(0x3fbf_4ee8_896e_3653), // 0x1.f4ee8896e3653p-4
        f64::from_bits(0x3fc8_74b7_3254_2e90), // 0x1.874b732542e90p-3
        f64::from_bits(0x3fd1_57ed_32de_2c47), // 0x1.157ed32de2c47p-2
        f64::from_bits(0x3fd6_fd1a_8cde_e642), // 0x1.6fd1a8cdee642p-2
        f64::from_bits(0x3fdc_f5a8_5331_2ac1), // 0x1.cf5a853312ac1p-2
        f64::from_bits(0x3fe1_852b_d667_6aa0), // 0x1.1852bd6676aa0p-1
        f64::from_bits(0x3fe4_8172_b990_8cdf), // 0x1.48172b9908cdfp-1
        f64::from_bits(0x3fe7_5409_6690_e9dd), // 0x1.754096690e9ddp-1
        f64::from_bits(0x3fe9_e2d2_336a_f45c), // 0x1.9e2d2336af45cp-1
        f64::from_bits(0x3fec_1622_eed2_3936), // 0x1.c1622eed23936p-1
        f64::from_bits(0x3fed_d9a0_1a8a_7241), // 0x1.dd9a01a8a7241p-1
        f64::from_bits(0x3fef_1cfa_b30b_7cd8), // 0x1.f1cfab30b7cd8p-1
        f64::from_bits(0x3fef_d496_1326_bc3f), // 0x1.fd4961326bc3fp-1
    ],
];

/// Each rule's weights, whose exact values sum to 1.
pub(crate) const WEIGHTS: [&[f64]; 14] = [
    // n = 3
    &[
        f64::from_bits(0x3fd1_c71c_71c7_1c72), // 0x1.1c71c71c71c72p-2
        f64::from_bits(0x3fdc_71c7_1c71_c71c), // 0x1.c71c71c71c71cp-2
        f64::from_bits(0x3fd1_c71c_71c7_1c72), // 0x1.1c71c71c71c72p-2
    ],
    // n = 4
    &[
        f64::from_bits(0x3fc6_4340_f7e7_b66b), // 0x1.64340f7e7b66bp-3
        f64::from_bits(0x3fd4_de5f_840c_24ca), // 0x1.4de5f840c24cap-2
        f64::from_bits(0x3fd4_de5f_840c_24ca), // 0x1.4de5f840c24cap-2
        f64::from_bits(0x3fc6_4340_f7e7_b66b), // 0x1.64340f7e7b66bp-3
    ],
    // n = 5
    &[
        f64::from_bits(0x3fbe_539e_c36e_038c), // 0x1.e539ec36e038cp-4
        f64::from_bits(0x3fce_a1da_25ae_415b), // 0x1.ea1da25ae415bp-3
        f64::from_bits(0x3fd2_3456_789a_bcdf), // 0x1.23456789abcdfp-2
        f64::from_bits(0x3fce_a1da_25ae_415b), // 0x1.ea1da25ae415bp-3
        f64::from_bits(0x3fbe_539e_c36e_038c), // 0x1.e539ec36e038cp-4
    ],
    // n = 6
    &[
        f64::from_bits(0x3fb5_edf6_01e2_dbf8), // 0x1.5edf601e2dbf8p-4
        f64::from_bits(0x3fc7_16b7_b579_4c1c), // 0x1.716b7b5794c1cp-3
        f64::from_bits(0x3fcd_f24d_4995_45e8), // 0x1.df24d499545e8p-3
        f64::from_bits(0x3fcd_f24d_4995_45e8), // 0x1.df24d499545e8p-3
        f64::from_bits(0x3fc7_16b7_b579_4c1c), // 0x1.716b7b5794c1cp-3
        f64::from_bits(0x3fb5_edf6_01e2_dbf8), // 0x1.5edf601e2dbf8p-4
    ],
    // n = 7
    &[
        f64::from_bits(0x3fb0_92f6_9f82_6d57), // 0x1.092f69f826d57p-4
        f64::from_bits(0x3fc1_e6b1_713d_8644), // 0x1.1e6b1713d8644p-3
        f64::from_bits(0x3fc8_6fe7_4ee3_2b3d), // 0x1.86fe74ee32b3dp-3
        f64::from_bits(0x3fca_bfd7_e03c_2fa6), // 0x1.abfd7e03c2fa6p-3
        f64::from_bits(0x3fc8_6fe7_4ee3_2b3d), // 0x1.86fe74ee32b3dp-3
        f64::from_bits(0x3fc1_e6b1_713d_8644), // 0x1.1e6b1713d8644p-3
        f64::from_bits(0x3fb0_92f6_9f82_6d57), // 0x1.092f69f826d57p-4
    ],
    // n = 8
    &[
        f64::from_bits(0x3fa9_ea1d_04ca_0374), // 0x1.9ea1d04ca0374p-5
        f64::from_bits(0x3fbc_76fb_531d_2b96), // 0x1.c76fb531d2b96p-4
        f64::from_bits(0x3fc4_13c5_0a25_5615), // 0x1.413c50a255615p-3
        f64::from_bits(0x3fc7_3636_0b19_9343), // 0x1.736360b199343p-3
        f64::from_bits(0x3fc7_3636_0b19_9343), // 0x1.736360b199343p-3
        f64::from_bits(0x3fc4_13c5_0a25_5615), // 0x1.413c50a255615p-3
        f64::from_bits(0x3fbc_76fb_531d_2b96), // 0x1.c76fb531d2b96p-4
        f64::from_bits(0x3fa9_ea1d_04ca_0374), // 0x1.9ea1d04ca0374p-5
    ],
    // n = 9
    &[
        f64::from_bits(0x3fa4_ce65_f803_eef8), // 0x1.4ce65f803eef8p-5
        f64::from_bits(0x3fb7_1f7a_9b22_2bea), // 0x1.71f7a9b222beap-4
        f64::from_bits(0x3fc0_add8_7c82_7506), // 0x1.0add87c827506p-3
        f64::from_bits(0x3fc3_fd7e_9838_d512), // 0x1.3fd7e9838d512p-3
        f64::from_bits(0x3fc5_22a4_3f65_486a), // 0x1.522a43f65486ap-3
        f64::from_bits(0x3fc3_fd7e_9838_d512), // 0x1.3fd7e9838d512p-3
        f64::from_bits(0x3fc0_add8_7c82_7506), // 0x1.0add87c827506p-3
        f64::from_bits(0x3fb7_1f7a_9b22_2bea), // 0x1.71f7a9b222beap-4
        f64::from_bits(0x3fa4_ce65_f803_eef8), // 0x1.4ce65f803eef8p-5
    ],
    // n = 10
    &[
        f64::from_bits(0x3fa1_115f_8b62_dc1f), // 0x1.1115f8b62dc1fp-5
        f64::from_bits(0x3fb3_2138_c878_efe5), // 0x1.32138c878efe5p-4
        f64::from_bits(0x3fbc_0b05_9d00_bc31), // 0x1.c0b059d00bc31p-4
        f64::from_bits(0x3fc1_3baa_7a55_9bfe), // 0x1.13baa7a559bfep-3
        f64::from_bits(0x3fc2_e9de_7014_d6ef), // 0x1.2e9de7014d6efp-3
        f64::from_bits(0x3fc2_e9de_7014_d6ef), // 0x1.2e9de7014d6efp-3
        f64::from_bits(0x3fc1_3baa_7a55_9bfe), // 0x1.13baa7a559bfep-3
        f64::from_bits(0x3fbc_0b05_9d00_bc31), // 0x1.c0b059d00bc31p-4
        f64::from_bits(0x3fb3_2138_c878_efe5), // 0x1.32138c878efe5p-4
        f64::from_bits(0x3fa1_115f_8b62_dc1f), // 0x1.1115f8b62dc1fp-5
    ],
    // n = 11
    &[
        f64::from_bits(0x3f9c_8097_265b_b925), // 0x1.c8097265bb925p-6
        f64::from_bits(0x3fb0_1304_7def_88cd), // 0x1.013047def88cdp-4
        f64::from_bits(0x3fb7_d85b_8dbf_f199), // 0x1.7d85b8dbff199p-4
        f64::from_bits(0x3fbd_d94b_1446_e05c), // 0x1.dd94b1446e05cp-4
        f64::from_bits(0x3fc0_d1ca_26fa_590f), // 0x1.0d1ca26fa590fp-3
        f64::from_bits(0x3fc1_779a_c87e_04d6), // 0x1.1779ac87e04d6p-3
        f64::from_bits(0x3fc0_d1ca_26fa_590f), // 0x1.0d1ca26fa590fp-3
        f64::from_bits(0x3fbd_d94b_1446_e05c), // 0x1.dd94b1446e05cp-4
        f64::from_bits(0x3fb7_d85b_8dbf_f199), // 0x1.7d85b8dbff199p-4
        f64::from_bits(0x3fb0_1304_7def_88cd), // 0x1.013047def88cdp-4
        f64::from_bits(0x3f9c_8097_265b_b925), // 0x1.c8097265bb925p-6
    ],
    // n = 12
    &[
        f64::from_bits(0x3f98_275d_9dea_6d8f), // 0x1.8275d9dea6d8fp-6
        f64::from_bits(0x3fab_6060_2bce_6181), // 0x1.b60602bce6181p-5
        f64::from_bits(0x3fb4_7d72_58f2_2d8f), // 0x1.47d7258f22d8fp-4
        f64::from_bits(0x3fba_0163_e6b1_ab72), // 0x1.a0163e6b1ab72p-4
        f64::from_bits(0x3fbd_e315_5c25_6ab5), // 0x1.de3155c256ab5p-4
        f64::from_bits(0x3fbf_e40c_e6d4_f025), // 0x1.fe40ce6d4f025p-4
        f64::from_bits(0x3fbf_e40c_e6d4_f025), // 0x1.fe40ce6d4f025p-4
        f64::from_bits(0x3fbd_e315_5c25_6ab5), // 0x1.de3155c256ab5p-4
        f64::from_bits(0x3fba_0163_e6b1_ab72), // 0x1.a0163e6b1ab72p-4
        f64::from_bits(0x3fb4_7d72_58f2_2d8f), // 0x1.47d7258f22d8fp-4
        f64::from_bits(0x3fab_6060_2bce_6181), // 0x1.b60602bce6181p-5
        f64::from_bits(0x3f98_275d_9dea_6d8f), // 0x1.8275d9dea6d8fp-6
    ],
    // n = 13
    &[
        f64::from_bits(0x3f94_ba51_c8f4_cebf), // 0x1.4ba51c8f4cebfp-6
        f64::from_bits(0x3fa7_9546_4d0f_bf51), // 0x1.795464d0fbf51p-5
        f64::from_bits(0x3fb1_c69b_7056_5cd5), // 0x1.1c69b70565cd5p-4
        f64::from_bits(0x3fb6_cd7c_cca4_a8d3), // 0x1.6cd7ccca4a8d3p-4
        f64::from_bits(0x3fba_99b7_5be0_a123), // 0x1.a99b75be0a123p-4
        f64::from_bits(0x3fbc_f6d8_e56e_9816), // 0x1.cf6d8e56e9816p-4
        f64::from_bits(0x3fbd_c43f_d1e1_5b8e), // 0x1.dc43fd1e15b8ep-4
        f64::from_bits(0x3fbc_f6d8_e56e_9816), // 0x1.cf6d8e56e9816p-4
        f64::from_bits(0x3fba_99b7_5be0_a123), // 0x1.a99b75be0a123p-4
        f64::from_bits(0x3fb6_cd7c_cca4_a8d3), // 0x1.6cd7ccca4a8d3p-4
        f64::from_bits(0x3fb1_c69b_7056_5cd5), // 0x1.1c69b70565cd5p-4
        f64::from_bits(0x3fa7_9546_4d0f_bf51), // 0x1.795464d0fbf51p-5
        f64::from_bits(0x3f94_ba51_c8f4_cebf), // 0x1.4ba51c8f4cebfp-6
    ],
    // n = 14
    &[
        f64::from_bits(0x3f91_fb2d_8b27_f553), // 0x1.1fb2d8b27f553p-6
        f64::from_bits(0x3fa4_853d_8adc_703d), // 0x1.4853d8adc703dp-5
        f64::from_bits(0x3faf_1bd7_4ef6_11c1), // 0x1.f1bd74ef611c1p-5
        f64::from_bits(0x3fb4_1f3b_bee2_d2f2), // 0x1.41f3bbee2d2f2p-4
        f64::from_bits(0x3fb7_bfb8_e2a8_f57e), // 0x1.7bfb8e2a8f57ep-4
        f64::from_bits(0x3fba_43f1_796f_ab09), // 0x1.a43f1796fab09p-4
        f64::from_bits(0x3fbb_8dc4_1551_4e34), // 0x1.b8dc415514e34p-4
        f64::from_bits(0x3fbb_8dc4_1551_4e34), // 0x1.b8dc415514e34p-4
        f64::from_bits(0x3fba_43f1_796f_ab09), // 0x1.a43f1796fab09p-4
        f64::from_bits(0x3fb7_bfb8_e2a8_f57e), // 0x1.7bfb8e2a8f57ep-4
        f64::from_bits(0x3fb4_1f3b_bee2_d2f2), // 0x1.41f3bbee2d2f2p-4
        f64::from_bits(0x3faf_1bd7_4ef6_11c1), // 0x1.f1bd74ef611c1p-5
        f64::from_bits(0x3fa4_853d_8adc_703d), // 0x1.4853d8adc703dp-5
        f64::from_bits(0x3f91_fb2d_8b27_f553), // 0x1.1fb2d8b27f553p-6
    ],
    // n = 15
    &[
        f64::from_bits(0x3f8f_7dc7_227a_291b), // 0x1.f7dc7227a291bp-7
        f64::from_bits(0x3fa2_0382_60b5_d026), // 0x1.2038260b5d026p-5
        f64::from_bits(0x3fab_6ec9_635f_1146), // 0x1.b6ec9635f1146p-5
        f64::from_bits(0x3fb1_dd73_b496_3161), // 0x1.1dd73b4963161p-4
        f64::from_bits(0x3fb5_484f_30a8_6ed1), // 0x1.5484f30a86ed1p-4
        f64::from_bits(0x3fb7_d41f_a76d_c267), // 0x1.7d41fa76dc267p-4
        f64::from_bits(0x3fb9_6633_f1fd_02ce), // 0x1.96633f1fd02cep-4
        f64::from_bits(0x3fb9_ee15_75f9_c980), // 0x1.9ee1575f9c980p-4
        f64::from_bits(0x3fb9_6633_f1fd_02ce), // 0x1.96633f1fd02cep-4
        f64::from_bits(0x3fb7_d41f_a76d_c267), // 0x1.7d41fa76dc267p-4
        f64::from_bits(0x3fb5_484f_30a8_6ed1), // 0x1.5484f30a86ed1p-4
        f64::from_bits(0x3fb1_dd73_b496_3161), // 0x1.1dd73b4963161p-4
        f64::from_bits(0x3fab_6ec9_635f_1146), // 0x1.b6ec9635f1146p-5
        f64::from_bits(0x3fa2_0382_60b5_d026), // 0x1.2038260b5d026p-5
        f64::from_bits(0x3f8f_7dc7_227a_291b), // 0x1.f7dc7227a291bp-7
    ],
    // n = 16
    &[
        f64::from_bits(0x3f8b_cdda_b4b7_c211), // 0x1.bcddab4b7c211p-7
        f64::from_bits(0x3f9f_dfb1_a2c1_265d), // 0x1.fdfb1a2c1265dp-6
        f64::from_bits(0x3fa8_5c4e_e79c_c258), // 0x1.85c4ee79cc258p-5
        f64::from_bits(0x3faf_e7af_2bad_386a), // 0x1.fe7af2bad386ap-5
        f64::from_bits(0x3fb3_25f6_1bca_3cbf), // 0x1.325f61bca3cbfp-4
        f64::from_bits(0x3fb5_a6eb_bb5a_75fc), // 0x1.5a6ebbb5a75fcp-4
        f64::from_bits(0x3fb7_5f8c_77e0_c00f), // 0x1.75f8c77e0c00fp-4
        f64::from_bits(0x3fb8_3fea_e80e_4dfc), // 0x1.83feae80e4dfcp-4
        f64::from_bits(0x3fb8_3fea_e80e_4dfc), // 0x1.83feae80e4dfcp-4
        f64::from_bits(0x3fb7_5f8c_77e0_c00f), // 0x1.75f8c77e0c00fp-4
        f64::from_bits(0x3fb5_a6eb_bb5a_75fc), // 0x1.5a6ebbb5a75fcp-4
        f64::from_bits(0x3fb3_25f6_1bca_3cbf), // 0x1.325f61bca3cbfp-4
        f64::from_bits(0x3faf_e7af_2bad_386a), // 0x1.fe7af2bad386ap-5
        f64::from_bits(0x3fa8_5c4e_e79c_c258), // 0x1.85c4ee79cc258p-5
        f64::from_bits(0x3f9f_dfb1_a2c1_265d), // 0x1.fdfb1a2c1265dp-6
        f64::from_bits(0x3f8b_cdda_b4b7_c211), // 0x1.bcddab4b7c211p-7
    ],
];

/// Each rule's (2n + 1)((2n)!)³/(n!)⁴, the reciprocal of its truncation's constant.
pub(crate) const CONSTANTS: [f64; 14] = [
    f64::from_bits(0x413e_c300_0000_0000), // n = 3: 0x1.ec30000000000p+20
    f64::from_bits(0x41da_7ef5_8000_0000), // n = 4: 0x1.a7ef580000000p+30
    f64::from_bits(0x4282_7193_4a80_0000), // n = 5: 0x1.271934a800000p+41
    f64::from_bits(0x4332_e34f_ac20_c000), // n = 6: 0x1.2e34fac20c000p+52
    f64::from_bits(0x43ea_b821_6ba3_78c0), // n = 7: 0x1.ab8216ba378c0p+63
    f64::from_bits(0x44a8_f392_b594_57f3), // n = 8: 0x1.8f392b59457f3p+75
    f64::from_bits(0x456d_bb94_a7d1_9a5b), // n = 9: 0x1.dbb94a7d19a5bp+87
    f64::from_bits(0x4636_0318_d457_7367), // n = 10: 0x1.60318d4577367p+100
    f64::from_bits(0x4703_d249_ed35_90d9), // n = 11: 0x1.3d249ed3590d9p+113
    f64::from_bits(0x47d5_5538_45a6_c12a), // n = 12: 0x1.5553845a6c12ap+126
    f64::from_bits(0x48ab_0aee_da4b_36c0), // n = 13: 0x1.b0aeeda4b36c0p+139
    f64::from_bits(0x4983_f08d_6b4b_c301), // n = 14: 0x1.3f08d6b4bc301p+153
    f64::from_bits(0x4a60_ec0e_8d04_4578), // n = 15: 0x1.0ec0e8d044578p+167
    f64::from_bits(0x4b40_6094_ed15_fc43), // n = 16: 0x1.06094ed15fc43p+181
];
