// Copyright 2026 Anthropic PBC
// SPDX-License-Identifier: Apache-2.0

// Each misspelled name comes with the one that was meant, if it can be used there.

use std::rc::Rc;

#[derive(Clone)]
struct Point {
    width: i32,
    height: i32,
}

impl Point {
    const ORIGIN: i32 = 0;

    fn area(&self) -> i32 {
        self.width * self.heigth
    }

    fn square(side: i32) -> Self {
        Self::sqaure(side)
    }
}

enum Direction {
    North,
    South,
}

trait Draw {
    fn paint(&self) {}
}

impl Draw for Point {}

mod shapes {
    pub fn circle() {}

    fn hidden() {}

    fn within() {
        hiden();
        super::compute_totl(1);
    }
}

macro_rules! shout {
    ($it:expr) => {
        $it
    };
}

fn compute_total(count: i32) -> i32 {
    count
}

fn in_scope() {
    let counter = 1;
    println!("{}", countr);
    for index in 0..3 {
        let add = |value: i32| vlaue + indx;
    }
    if let Some(inner) = Some(1) {
        iner;
    }
    // These are out of scope, or too far from any name.
    inne;
    x;
    compute;
}

fn types() {
    let first: Strng;
    let second: u46;
}

fn paths() {
    Direction::Nroth;
    Point::ORIGN;
    shapes::cirlce();
    // It is private.
    shapes::hiden();
    std::mme::swap;
}

fn members(point: &Point, shared: Rc<Point>, boxed: Box<Point>, mut list: Vec<i32>, text: String) {
    point.aera();
    point.pant();
    point.clnoe();
    shared.aera();
    boxed.widht;
    list.psuh(1);
    list.itre();
    text.trmi();
    Point { width: 1, heigth: 2 };
}

fn macros() {
    prinltn!("x");
}

fn own_macros() {
    shuot!(1);
}

fn main() {}
