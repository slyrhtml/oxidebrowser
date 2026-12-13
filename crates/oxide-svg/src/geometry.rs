//! Points and affine transforms.

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Point {
    pub x: f32,
    pub y: f32,
}

pub(crate) fn point(x: f32, y: f32) -> Point {
    Point { x, y }
}

/// `x' = a·x + c·y + e` and `y' = b·x + d·y + f`, as SVG writes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Matrix {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

impl Matrix {
    pub const IDENTITY: Self = Self::new([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    pub const fn new([a, b, c, d, e, f]: [f32; 6]) -> Self {
        Self { a, b, c, d, e, f }
    }

    pub fn translate(x: f32, y: f32) -> Self {
        Self::new([1.0, 0.0, 0.0, 1.0, x, y])
    }

    pub fn scale(x: f32, y: f32) -> Self {
        Self::new([x, 0.0, 0.0, y, 0.0, 0.0])
    }

    /// Applies `inner` first, then this.
    pub fn then_within(self, inner: Self) -> Self {
        Self::new([
            self.a * inner.a + self.c * inner.b,
            self.b * inner.a + self.d * inner.b,
            self.a * inner.c + self.c * inner.d,
            self.b * inner.c + self.d * inner.d,
            self.a * inner.e + self.c * inner.f + self.e,
            self.b * inner.e + self.d * inner.f + self.f,
        ])
    }

    pub fn apply(self, p: Point) -> Point {
        point(
            self.a * p.x + self.c * p.y + self.e,
            self.b * p.x + self.d * p.y + self.f,
        )
    }

    /// `None` if it flattens everything onto a line.
    pub fn inverse(self) -> Option<Self> {
        let det = self.a * self.d - self.b * self.c;
        if !det.is_finite() || det.abs() < 1.0e-12 {
            return None;
        }
        let (a, b, c, d) = (self.d / det, -self.b / det, -self.c / det, self.a / det);
        Some(Self::new([
            a,
            b,
            c,
            d,
            -(a * self.e + c * self.f),
            -(b * self.e + d * self.f),
        ]))
    }

    /// Roughly the most this stretches any length.
    pub fn stretch(self) -> f32 {
        (self.a * self.a + self.b * self.b)
            .max(self.c * self.c + self.d * self.d)
            .sqrt()
    }
}

/// The `transform` attribute. What cannot be read ends the list.
pub(crate) fn transform(text: &str) -> Matrix {
    let mut matrix = Matrix::IDENTITY;
    let mut rest = text;
    while let Some(open) = rest.find('(') {
        let name = rest[..open].trim_matches(|c: char| c.is_ascii_whitespace() || c == ',');
        let Some(close) = rest[open..].find(')') else {
            break;
        };
        let numbers = crate::path::numbers(&rest[open + 1..open + close]);
        rest = &rest[open + close + 1..];
        let step = match (name, numbers.as_slice()) {
            ("matrix", &[a, b, c, d, e, f]) => Matrix::new([a, b, c, d, e, f]),
            ("translate", &[x]) => Matrix::translate(x, 0.0),
            ("translate", &[x, y]) => Matrix::translate(x, y),
            ("scale", &[s]) => Matrix::scale(s, s),
            ("scale", &[x, y]) => Matrix::scale(x, y),
            ("rotate", &[angle]) => rotate(angle),
            ("rotate", &[angle, x, y]) => Matrix::translate(x, y)
                .then_within(rotate(angle))
                .then_within(Matrix::translate(-x, -y)),
            ("skewX", &[angle]) => Matrix::new([1.0, 0.0, angle.to_radians().tan(), 1.0, 0.0, 0.0]),
            ("skewY", &[angle]) => Matrix::new([1.0, angle.to_radians().tan(), 0.0, 1.0, 0.0, 0.0]),
            _ => break,
        };
        matrix = matrix.then_within(step);
    }
    matrix
}

fn rotate(degrees: f32) -> Matrix {
    let (sin, cos) = degrees.to_radians().sin_cos();
    Matrix::new([cos, sin, -sin, cos, 0.0, 0.0])
}
