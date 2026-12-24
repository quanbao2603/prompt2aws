//! Adaptive grid geometry and direction primitives for orthogonal edge routing.

use p2a_schema::layout::PortSide;

use crate::geometry::IntPoint;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum GridDir {
    East = 0,
    West = 1,
    South = 2,
    North = 3,
}

impl GridDir {
    pub(super) const ALL: [Self; 4] = [Self::East, Self::West, Self::South, Self::North];

    pub(super) const fn delta(self) -> (i32, i32) {
        match self {
            Self::East => (1, 0),
            Self::West => (-1, 0),
            Self::South => (0, 1),
            Self::North => (0, -1),
        }
    }

    pub(super) const fn from_port_side(side: PortSide) -> Self {
        match side {
            PortSide::Right => Self::East,
            PortSide::Left => Self::West,
            PortSide::Bottom => Self::South,
            PortSide::Top => Self::North,
        }
    }

    pub(super) const fn opposite(self) -> Self {
        match self {
            Self::East => Self::West,
            Self::West => Self::East,
            Self::South => Self::North,
            Self::North => Self::South,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct GridSpec {
    pub step: i32,
    pub ox: i32,
    pub oy: i32,
    pub w: i32,
    pub h: i32,
}

impl GridSpec {
    pub(super) const fn cell_point(self, gx: i32, gy: i32) -> IntPoint {
        IntPoint::new(self.ox + gx * self.step, self.oy + gy * self.step)
    }

    pub(super) fn cell_count(self) -> usize {
        (self.w as usize).saturating_mul(self.h as usize)
    }
}
