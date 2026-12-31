use super::Operation;

pub(super) const FIXTURES: [Fixture; 40] = [
    Fixture::new(Operation::PlusOne, "", &[10, 20, 30, 41]),
    Fixture::new(Operation::PlusTwo, "", &[10, 20, 30, 42]),
    Fixture::new(Operation::PlusThree, "", &[10, 20, 30, 43]),
    Fixture::new(Operation::PlusFour, "", &[10, 20, 30, 44]),
    Fixture::new(Operation::PlusN, "01 0110", &[10, 20, 30, 51]),
    Fixture::new(
        Operation::PushOneLeftDeltaZeroRightZero,
        "",
        &[10, 20, 30, 40, 0],
    ),
    Fixture::new(
        Operation::PushOneLeftDeltaZeroRightNonZero,
        "1 11",
        &[10, 20, 30, 40, 3],
    ),
    Fixture::new(
        Operation::PushOneLeftDeltaOneRightZero,
        "",
        &[10, 20, 30, 41, 0],
    ),
    Fixture::new(
        Operation::PushOneLeftDeltaOneRightNonZero,
        "1 01",
        &[10, 20, 30, 41, 2],
    ),
    Fixture::new(
        Operation::PushOneLeftDeltaNRightZero,
        "1 11",
        &[10, 20, 30, 43, 0],
    ),
    Fixture::new(
        Operation::PushOneLeftDeltaNRightNonZero,
        "1 01 1 11",
        &[10, 20, 30, 44, 4],
    ),
    Fixture::new(
        Operation::PushOneLeftDeltaNRightNonZeroPack6Bits,
        "101 010",
        &[10, 20, 30, 47, 3],
    ),
    Fixture::new(
        Operation::PushOneLeftDeltaNRightNonZeroPack8Bits,
        "1001 0010",
        &[10, 20, 30, 51, 5],
    ),
    Fixture::new(
        Operation::PushTwoLeftDeltaZero,
        "1 01 1 11",
        &[10, 20, 30, 40, 2, 3],
    ),
    Fixture::new(
        Operation::PushTwoPack5LeftDeltaZero,
        "10001 10100",
        &[10, 20, 30, 40, 17, 5],
    ),
    Fixture::new(
        Operation::PushThreeLeftDeltaZero,
        "1 10 1 01 1 11",
        &[10, 20, 30, 40, 1, 2, 3],
    ),
    Fixture::new(
        Operation::PushThreePack5LeftDeltaZero,
        "10001 10100 01011",
        &[10, 20, 30, 40, 17, 5, 26],
    ),
    Fixture::new(
        Operation::PushTwoLeftDeltaOne,
        "1 01 1 11",
        &[10, 20, 30, 41, 2, 3],
    ),
    Fixture::new(
        Operation::PushTwoPack5LeftDeltaOne,
        "10001 10100",
        &[10, 20, 30, 41, 17, 5],
    ),
    Fixture::new(
        Operation::PushThreeLeftDeltaOne,
        "1 10 1 01 1 11",
        &[10, 20, 30, 41, 1, 2, 3],
    ),
    Fixture::new(
        Operation::PushThreePack5LeftDeltaOne,
        "10001 10100 01011",
        &[10, 20, 30, 41, 17, 5, 26],
    ),
    Fixture::new(
        Operation::PushTwoLeftDeltaN,
        "110000 1 01 1 11",
        &[10, 20, 30, 45, 2, 3],
    ),
    Fixture::new(
        Operation::PushTwoPack5LeftDeltaN,
        "110000 10001 10100",
        &[10, 20, 30, 45, 17, 5],
    ),
    Fixture::new(
        Operation::PushThreeLeftDeltaN,
        "110000 1 10 1 01 1 11",
        &[10, 20, 30, 45, 1, 2, 3],
    ),
    Fixture::new(
        Operation::PushThreePack5LeftDeltaN,
        "110000 10001 10100 01011",
        &[10, 20, 30, 45, 17, 5, 26],
    ),
    Fixture::new(
        Operation::PushN,
        "010000 101000 1 01 1 11",
        &[10, 20, 30, 45, 2, 3],
    ),
    Fixture::new(
        Operation::PushNAndNonTopological,
        "1 00100000 0 1 10100000 1 00000000 010000 1 01 1 11",
        &[13, 20, 28, 41, 2, 3],
    ),
    Fixture::new(Operation::PopOnePlusOne, "", &[10, 20, 31]),
    Fixture::new(Operation::PopOnePlusN, "1 11", &[10, 20, 34]),
    Fixture::new(Operation::PopAllButOnePlusOne, "", &[11]),
    Fixture::new(Operation::PopAllButOnePlusN, "1 11", &[14]),
    Fixture::new(Operation::PopAllButOnePlusNPack3Bits, "101", &[16]),
    Fixture::new(Operation::PopAllButOnePlusNPack6Bits, "101001", &[48]),
    Fixture::new(Operation::PopNPlusOne, "1 01", &[10, 21]),
    Fixture::new(Operation::PopNPlusN, "1 01 10100000", &[10, 17]),
    Fixture::new(
        Operation::PopNAndNonTopological,
        "1 01 1 00100000 1 10100000",
        &[12, 17],
    ),
    Fixture::new(
        Operation::NonTopologicalComplex,
        "1 00100000 0 1 10100000 1 00000000",
        &[12, 20, 27, 40],
    ),
    Fixture::new(
        Operation::NonTopologicalPenultimatePlusOne,
        "",
        &[10, 20, 31, 40],
    ),
    Fixture::new(
        Operation::NonTopologicalComplexPack4Bits,
        "1 1010 0 1 0101 1 1110",
        &[8, 20, 33, 40],
    ),
    Fixture::new(Operation::FieldPathEncodeFinish, "", &[10, 20, 30, 40]),
];

pub(super) struct Fixture {
    pub(super) operation: Operation,
    pub(super) operands: &'static str,
    pub(super) expected: &'static [u16],
}

impl Fixture {
    const fn new(operation: Operation, operands: &'static str, expected: &'static [u16]) -> Self {
        Self {
            operation,
            operands,
            expected,
        }
    }
}
