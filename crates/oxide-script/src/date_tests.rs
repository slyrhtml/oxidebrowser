//! `Date`.

use crate::{
    Realm,
    runs::{check, throws},
};

#[test]
fn a_date_is_built_from_a_number_a_string_or_parts() {
    check(&[
        ("new Date(0).toISOString()", "'1970-01-01T00:00:00.000Z'"),
        (
            "new Date(1797336000000).toISOString()",
            "'2026-12-15T12:00:00.000Z'",
        ),
        (
            "new Date(-1000).toISOString()",
            "'1969-12-31T23:59:59.000Z'",
        ),
        ("new Date(2026, 11, 15, 12).getTime()", "1797336000000"),
        (
            "new Date(2000, 1, 29, 23, 59, 59).getTime()",
            "951868799000",
        ),
        ("Date.UTC(2026, 11, 15, 12)", "1797336000000"),
        ("Date.UTC(2024, 1, 29)", "1709164800000"),
        ("Date.UTC(2026)", "1767225600000"),
        // Months and days out of range carry over.
        (
            "new Date(2026, 12, 1).toISOString()",
            "'2027-01-01T00:00:00.000Z'",
        ),
        (
            "new Date(2026, 0, 32).toISOString()",
            "'2026-02-01T00:00:00.000Z'",
        ),
        (
            "new Date(2026, -1, 1).toISOString()",
            "'2025-12-01T00:00:00.000Z'",
        ),
        (
            "new Date(2026, 0, 0).toISOString()",
            "'2025-12-31T00:00:00.000Z'",
        ),
        // Years 0 to 99 are of the twentieth century.
        ("new Date(99, 0).getFullYear()", "1999"),
        ("new Date(0, 0).getFullYear()", "1900"),
        ("new Date(100, 0).getFullYear()", "100"),
        ("new Date(new Date(5)).getTime()", "5"),
        ("new Date(1.9).getTime()", "1"),
        ("new Date(8.64e15).getTime()", "8640000000000000"),
        ("new Date(8.64e15 + 1).getTime()", "NaN"),
        ("new Date(NaN).getTime()", "NaN"),
        ("typeof Date.now()", "'number'"),
        ("Math.abs(Date.now() - new Date().getTime()) < 1000", "true"),
        ("Date.now() > 1.7e12", "true"),
        ("typeof Date()", "'string'"),
        (
            "[typeof Date, Date.name, Date.length]",
            "[ 'function', 'Date', 7 ]",
        ),
    ]);
}

#[test]
fn the_parts_of_a_date() {
    check(&[
        (
            "const d = new Date(1797336000000);
             [d.getFullYear(), d.getMonth(), d.getDate(), d.getDay(), d.getHours(), d.getMinutes(), d.getSeconds(), d.getMilliseconds()]",
            "[ 2026, 11, 15, 2, 12, 0, 0, 0 ]",
        ),
        (
            "const d = new Date(1769855415123);
             [d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate(), d.getUTCDay(), d.getUTCHours(), d.getUTCMinutes(), d.getUTCSeconds(), d.getUTCMilliseconds()]",
            "[ 2026, 0, 31, 6, 10, 30, 15, 123 ]",
        ),
        // Before 1970.
        (
            "const d = new Date(-1); [d.getFullYear(), d.getMonth(), d.getDate(), d.getDay(), d.getHours(), d.getMilliseconds()]",
            "[ 1969, 11, 31, 3, 23, 999 ]",
        ),
        (
            "const d = new Date(-2203891200000); [d.getFullYear(), d.getMonth(), d.getDate(), d.getDay()]",
            "[ 1900, 2, 1, 4 ]",
        ),
        ("new Date(1797336000000).getTimezoneOffset()", "0"),
        ("new Date(NaN).getTimezoneOffset()", "NaN"),
        ("[new Date(NaN).getFullYear(), new Date(NaN).getDay()]", "[ NaN, NaN ]"),
        ("new Date(1797336000000).valueOf()", "1797336000000"),
    ]);
}

#[test]
fn setting_the_parts_of_a_date() {
    check(&[
        (
            "const d = new Date(1797336000000); d.setDate(31); d.toISOString()",
            "'2026-12-31T12:00:00.000Z'",
        ),
        // The month rolls over.
        (
            "const d = new Date(Date.UTC(2026, 0, 31)); d.setMonth(1); d.toISOString()",
            "'2026-03-03T00:00:00.000Z'",
        ),
        (
            "const d = new Date(Date.UTC(2026, 0, 15)); d.setDate(0); d.toISOString()",
            "'2025-12-31T00:00:00.000Z'",
        ),
        (
            "const d = new Date(0); [d.setHours(25, 61, 61, 1001), d.toISOString()]",
            "[ 93722001, '1970-01-02T02:02:02.001Z' ]",
        ),
        (
            "const d = new Date(0); d.setFullYear(2024, 1, 29); d.toISOString()",
            "'2024-02-29T00:00:00.000Z'",
        ),
        (
            "const d = new Date(0); d.setMinutes(90); d.setSeconds(30, 500); d.toISOString()",
            "'1970-01-01T01:30:30.500Z'",
        ),
        (
            "const d = new Date(0); d.setUTCMilliseconds(1500); d.toISOString()",
            "'1970-01-01T00:00:01.500Z'",
        ),
        (
            "const d = new Date(0); [d.setTime(86400000), d.getTime()]",
            "[ 86400000, 86400000 ]",
        ),
        ("const d = new Date(0); d.setDate(); d.getTime()", "NaN"),
        ("const d = new Date(0); d.setHours(NaN); d.getTime()", "NaN"),
        // An invalid date stays so, except that setting its year starts it afresh.
        ("const d = new Date(NaN); d.setMonth(3); d.getTime()", "NaN"),
        (
            "const d = new Date(NaN); d.setFullYear(2020); d.toISOString()",
            "'2020-01-01T00:00:00.000Z'",
        ),
    ]);
}

#[test]
fn dates_are_written_out() {
    check(&[
        (
            "new Date(1797336000000).toString()",
            "'Tue Dec 15 2026 12:00:00 GMT+0000 (Coordinated Universal Time)'",
        ),
        (
            "new Date(1797336000000).toDateString()",
            "'Tue Dec 15 2026'",
        ),
        (
            "new Date(1797336000000).toTimeString()",
            "'12:00:00 GMT+0000 (Coordinated Universal Time)'",
        ),
        (
            "new Date(1797336000000).toUTCString()",
            "'Tue, 15 Dec 2026 12:00:00 GMT'",
        ),
        (
            "new Date(1797336000000).toLocaleDateString()",
            "'12/15/2026'",
        ),
        (
            "new Date(1797336000000).toLocaleTimeString()",
            "'12:00:00 PM'",
        ),
        (
            "new Date(1797336000000).toLocaleString()",
            "'12/15/2026, 12:00:00 PM'",
        ),
        (
            "new Date(0).toLocaleString('en-US')",
            "'1/1/1970, 12:00:00 AM'",
        ),
        (
            "new Date(1769855415000).toLocaleTimeString()",
            "'10:30:15 AM'",
        ),
        (
            "new Date(951868799000).toLocaleTimeString()",
            "'11:59:59 PM'",
        ),
        (
            "`${new Date(0)}`",
            "'Thu Jan 01 1970 00:00:00 GMT+0000 (Coordinated Universal Time)'",
        ),
        ("String(new Date(0)).slice(0, 15)", "'Thu Jan 01 1970'"),
        // Years outside 0 to 9999.
        (
            "new Date(Date.UTC(10000, 0)).toISOString()",
            "'+010000-01-01T00:00:00.000Z'",
        ),
        (
            "new Date(-62198755200000).toISOString()",
            "'-000001-01-01T00:00:00.000Z'",
        ),
        (
            "new Date(-62198755200000).toDateString()",
            "'Fri Jan 01 -000001'",
        ),
        ("new Date(NaN).toString()", "'Invalid Date'"),
        ("new Date(NaN).toUTCString()", "'Invalid Date'"),
        ("new Date(NaN).toLocaleDateString()", "'Invalid Date'"),
        ("new Date(NaN).toJSON()", "null"),
        (
            "JSON.stringify({ at: new Date(0) })",
            "'{\"at\":\"1970-01-01T00:00:00.000Z\"}'",
        ),
        ("JSON.stringify(new Date(NaN))", "'null'"),
        ("new Date(0)", "1970-01-01T00:00:00.000Z"),
        ("new Date('nonsense')", "Invalid Date"),
        ("[new Date(0)]", "[ 1970-01-01T00:00:00.000Z ]"),
        (
            "Object.prototype.toString.call(new Date)",
            "'[object Date]'",
        ),
    ]);
    throws(&[(
        "new Date(NaN).toISOString()",
        "RangeError: invalid time value",
    )]);
}

#[test]
fn iso_strings_are_read() {
    check(&[
        ("Date.parse('1970-01-01T00:00:00Z')", "0"),
        ("Date.parse('2026-12-15T12:00:00.000Z')", "1797336000000"),
        ("Date.parse('2026-12-15T12:00:00Z')", "1797336000000"),
        ("Date.parse('2026-12-15T12:00Z')", "1797336000000"),
        ("Date.parse('2026-12-15')", "1797292800000"),
        ("Date.parse('2026-12')", "1796083200000"),
        ("Date.parse('2026')", "1767225600000"),
        // No zone means local time, which is UTC here.
        ("Date.parse('2026-12-15T12:00:00')", "1797336000000"),
        ("Date.parse('2026-12-15 12:00:00')", "1797336000000"),
        // Zones.
        ("Date.parse('2026-12-15T15:30:00-05:00')", "1797366600000"),
        ("Date.parse('2026-12-15T15:30:00-0500')", "1797366600000"),
        ("Date.parse('2026-12-15T17:00:00+05:00')", "1797336000000"),
        // Fractions are cut to milliseconds.
        ("Date.parse('2026-12-15T12:00:00.5Z') % 1000", "500"),
        ("Date.parse('2026-12-15T12:00:00.123456Z') % 1000", "123"),
        ("Date.parse('+010000-01-01T00:00:00Z')", "253402300800000"),
        ("Date.parse('2026-12-15T24:00:00Z')", "1797379200000"),
        ("Date.parse('  2026-12-15T12:00:00Z  ')", "1797336000000"),
        (
            "new Date('2026-12-15T12:00:00Z').getTime()",
            "1797336000000",
        ),
        ("Date.parse('2024-02-29')", "1709164800000"),
    ]);
    for invalid in [
        "2026-13-01",
        "2026-00-10",
        "2026-02-30",
        "2025-02-29",
        "2026-12-32",
        "2026-12-15T25:00:00Z",
        "2026-12-15T24:00:01Z",
        "2026-12-15T12:60:00Z",
        "2026-12-15T12:00:60Z",
        "2026-12-15T12Z",
        "2026-12-15T12:00:00+25:00",
        "-000000-01-01T00:00:00Z",
        "2026-12-15T",
        "",
        "yesterday",
    ] {
        let source = format!("Date.parse('{invalid}')");
        assert_eq!(Realm::new().run(&source).unwrap(), "NaN", "{invalid}");
    }
}

#[test]
fn other_ways_of_writing_a_date_are_read() {
    check(&[
        // What `toString` and `toUTCString` write.
        (
            "Date.parse('Tue Dec 15 2026 12:00:00 GMT+0000 (Coordinated Universal Time)')",
            "1797336000000",
        ),
        (
            "Date.parse('Tue, 15 Dec 2026 12:00:00 GMT')",
            "1797336000000",
        ),
        (
            "Date.parse('Tue Dec 15 2026 17:00:00 GMT+0500')",
            "1797336000000",
        ),
        // Months written out, in either order.
        ("Date.parse('Dec 15, 2026')", "1797292800000"),
        ("Date.parse('December 15, 2026 12:00:00')", "1797336000000"),
        ("Date.parse('15 December 2026')", "1797292800000"),
        ("Date.parse('15-Dec-2026')", "1797292800000"),
        ("Date.parse('Dec 15th, 2026')", "1797292800000"),
        (
            "Date.parse('sept 1 2026') === Date.parse('September 1, 2026')",
            "true",
        ),
        ("Date.parse('Dec 15 2026 3:30 PM')", "1797348600000"),
        ("Date.parse('Dec 15 2026 12:00 AM')", "1797292800000"),
        ("Date.parse('Dec 15 2026 12:00 PM')", "1797336000000"),
        ("Date.parse('Dec 15 2026 12:00:00 UTC')", "1797336000000"),
        ("Date.parse('Dec 15 2026 12:00:00 Z')", "1797336000000"),
        ("Date.parse('Dec 15 2026 12:00:00 -0500')", "1797354000000"),
        // Numbers with slashes are month, day, year.
        ("Date.parse('12/15/2026')", "1797292800000"),
        ("Date.parse('12/15/2026 12:00:00')", "1797336000000"),
        ("Date.parse('2026/12/15')", "1797292800000"),
        ("Date.parse('12/15/99')", "945216000000"),
        ("Date.parse('12/15/26')", "1797292800000"),
        ("Date.parse('2026-12-15 3:30 PM')", "1797348600000"),
        (
            "new Date('Jan 31, 2026 10:30:15').getTime()",
            "1769855415000",
        ),
    ]);
    for invalid in [
        "Dec 32 2026",
        "Feb 30 2026",
        "Foo 15 2026",
        "Dec 2026",
        "13/15/2026",
        "Dec 15 2026 25:00",
        "Dec 15 2026 13:00 PM",
        "Dec 15 2026 12:00:00 GMT+9",
    ] {
        let source = format!("Date.parse('{invalid}')");
        assert_eq!(Realm::new().run(&source).unwrap(), "NaN", "{invalid}");
    }
}

#[test]
fn dates_do_arithmetic_and_compare() {
    check(&[
        ("new Date(5000) - new Date(2000)", "3000"),
        ("new Date(5000) > new Date(2000)", "true"),
        ("new Date(5000) < new Date(2000)", "false"),
        ("+new Date(5000)", "5000"),
        (
            "new Date(2026, 11, 15) - new Date(2026, 0, 1) === 348 * 86400000",
            "true",
        ),
        // `+` writes the date out, as a string does.
        (
            "new Date(0) + 1",
            "'Thu Jan 01 1970 00:00:00 GMT+0000 (Coordinated Universal Time)1'",
        ),
        // `==` compares the string form; two dates are two objects.
        (
            "const a = new Date(1), b = new Date(1); [a == b, a === b, +a === +b]",
            "[ false, false, true ]",
        ),
        (
            "new Date(0) == 'Thu Jan 01 1970 00:00:00 GMT+0000 (Coordinated Universal Time)'",
            "true",
        ),
        (
            "[new Date(3), new Date(1), new Date(2)].sort((a, b) => a - b).map(Number)",
            "[ 1, 2, 3 ]",
        ),
        ("Math.max(new Date(1), new Date(9))", "9"),
        ("new Date(2026, 0, 31).getDate() + 1", "32"),
        (
            "const d = new Date(Date.UTC(2026, 0, 31)); d.setDate(d.getDate() + 30); d.toISOString().slice(0, 10)",
            "'2026-03-02'",
        ),
    ]);
}

#[test]
fn dates_cover_every_day_between_1900_and_2100() {
    // Walks day by day and checks that reading the parts and building from
    // them agree, which they cannot do unless the calendar is right.
    check(&[(
        "let t = Date.UTC(1900, 0, 1), bad = 0, days = 0, weekday = 1; // Monday
         const end = Date.UTC(2100, 0, 1);
         for (; t < end; t += 86400000, days++, weekday = (weekday + 1) % 7) {
           const d = new Date(t);
           if (Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate()) !== t) bad++;
           if (d.getUTCDay() !== weekday) bad++;
           if (Date.parse(d.toISOString()) !== t) bad++;
           if (Date.parse(d.toUTCString()) !== t) bad++;
         }
         [bad, days]",
        "[ 0, 73049 ]",
    )]);
}

#[test]
fn dates_refuse_misuse() {
    throws(&[
        (
            "Date.prototype.getTime.call({})",
            "TypeError: this is not a Date",
        ),
        (
            "Date.prototype.setDate.call(1, 2)",
            "TypeError: this is not a Date",
        ),
        (
            "Date.prototype.toString.call('x')",
            "TypeError: this is not a Date",
        ),
    ]);
}

#[test]
fn dates_can_be_extended() {
    check(&[(
        "class Day extends Date { next() { return new Day(this.getTime() + 86400000) } }
         const d = new Day(0).next(); [d instanceof Date, d instanceof Day, d.getUTCDate()]",
        "[ true, true, 2 ]",
    )]);
}

#[test]
fn random_text_never_stops_the_parser() {
    // Pieces that a date is written from, and some that it is not.
    let pieces = [
        "2026",
        "-",
        "12",
        "15",
        "T",
        ":",
        "Z",
        "+",
        "05",
        "00",
        ".",
        "123456789",
        "Dec",
        "December",
        "Tue",
        "PM",
        "am",
        "GMT",
        "UTC",
        "(",
        ")",
        ",",
        " ",
        "/",
        "99",
        "9999999999999999999999",
        "é",
        "日本",
        "\u{1F600}",
        "th",
        "24",
        "60",
        "-0500",
        "+01:00",
        "e",
        "0x",
        "'",
    ];
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mut realm = Realm::new();
    let mut read = 0;
    for _ in 0..3000 {
        let mut written = String::new();
        for _ in 0..(next() % 12) {
            written.push_str(pieces[(next() % pieces.len() as u64) as usize]);
        }
        let source = format!("Date.parse({written:?})");
        // Any answer is fine, as long as it is a number and not a crash.
        let result = realm
            .run(&source)
            .unwrap_or_else(|e| panic!("{source}: {e}"));
        read += usize::from(result != "NaN");
    }
    // Some of them were dates.
    assert!(read > 0);
}

#[test]
fn huge_times_and_parts_are_invalid_not_a_crash() {
    check(&[
        ("new Date(1e300).getTime()", "NaN"),
        ("new Date(Infinity, 0).getTime()", "NaN"),
        ("new Date(2026, 1e300).getTime()", "NaN"),
        ("new Date(2026, 0, 1e300).getTime()", "NaN"),
        ("new Date(1e7, 0).getTime()", "NaN"),
        ("Date.UTC(275760, 8, 13)", "8640000000000000"),
        ("Date.UTC(275760, 8, 13, 0, 0, 0, 1)", "NaN"),
        (
            "new Date(-8.64e15).toISOString()",
            "'-271821-04-20T00:00:00.000Z'",
        ),
        (
            "const d = new Date(8.64e15); d.setMilliseconds(1); d.getTime()",
            "NaN",
        ),
    ]);
}
