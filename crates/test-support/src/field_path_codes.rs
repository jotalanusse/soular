pub const PLUS_ONE: &str = "0";
pub const PLUS_TWO: &str = "1110";
pub const PLUS_FOUR: &str = "11011111";
pub const PUSH_ONE_LEFT_DELTA_ZERO_RIGHT_ZERO: &str = "110110001101";
pub const PUSH_ONE_LEFT_DELTA_N_RIGHT_NON_ZERO_PACK_6_BITS: &str = "1111";
pub const PUSH_TWO_LEFT_DELTA_ZERO: &str = "1101100011001000";
pub const POP_ALL_BUT_ONE_PLUS_ONE: &str = "110011";
pub const FINISH: &str = "10";

/// Native names, raw weights and stream-order codes from the qualified source family.
pub const NATIVE_OPERATIONS: [(&str, u32, &str); 40] = [
    ("PlusOne", 36271, "0"),
    ("PlusTwo", 10334, "1110"),
    ("PlusThree", 1375, "110010"),
    ("PlusFour", 646, "11011111"),
    ("PlusN", 4128, "11010"),
    ("PushOneLeftDeltaZeroRightZero", 35, "110110001101"),
    ("PushOneLeftDeltaZeroRightNonZero", 3, "110110001100101"),
    ("PushOneLeftDeltaOneRightZero", 521, "11011010"),
    ("PushOneLeftDeltaOneRightNonZero", 2942, "11000"),
    ("PushOneLeftDeltaNRightZero", 560, "11011100"),
    ("PushOneLeftDeltaNRightNonZero", 471, "11011001"),
    ("PushOneLeftDeltaNRightNonZeroPack6Bits", 10530, "1111"),
    ("PushOneLeftDeltaNRightNonZeroPack8Bits", 251, "110110110"),
    ("PushTwoLeftDeltaZero", 0, "1101100011001000"),
    ("PushTwoPack5LeftDeltaZero", 0, "11011000110010011"),
    ("PushThreeLeftDeltaZero", 0, "11011000110010010"),
    ("PushThreePack5LeftDeltaZero", 0, "11011000110011101"),
    ("PushTwoLeftDeltaOne", 0, "11011000110011100"),
    ("PushTwoPack5LeftDeltaOne", 0, "11011000110011111"),
    ("PushThreeLeftDeltaOne", 0, "11011000110011110"),
    ("PushThreePack5LeftDeltaOne", 0, "11011000110011001"),
    ("PushTwoLeftDeltaN", 0, "11011000110011000"),
    ("PushTwoPack5LeftDeltaN", 0, "11011000110011011"),
    ("PushThreeLeftDeltaN", 0, "11011000110011010"),
    ("PushThreePack5LeftDeltaN", 0, "1101100011000101"),
    ("PushN", 0, "1101100011000100"),
    ("PushNAndNonTopographical", 310, "110111011"),
    ("PopOnePlusOne", 2, "110110001100001"),
    ("PopOnePlusN", 0, "1101100011000111"),
    ("PopAllButOnePlusOne", 1837, "110011"),
    ("PopAllButOnePlusN", 149, "110110000"),
    ("PopAllButOnePlusNPack3Bits", 300, "110111010"),
    ("PopAllButOnePlusNPack6Bits", 634, "11011110"),
    ("PopNPlusOne", 0, "1101100011000110"),
    ("PopNPlusN", 0, "1101100011000001"),
    ("PopNAndNonTopographical", 1, "1101100011000000"),
    ("NonTopoComplex", 76, "11011000111"),
    ("NonTopoPenultimatePluseOne", 271, "110110111"),
    ("NonTopoComplexPack4Bits", 99, "1101100010"),
    ("FieldPathEncodeFinish", 25474, "10"),
];
