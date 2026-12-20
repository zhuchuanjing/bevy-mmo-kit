//! 用实际半米格和查询序列复测寻路。文件读取、结果比对与日志不计入搜索耗时。
use bevy_mmo_terrain::grid::Grid;
use std::{collections::HashMap, env, fs, hint::black_box, path::PathBuf, time::Instant};

fn main() {
    let [_, input, output, rounds]: [String; 4] =
        env::args().collect::<Vec<_>>().try_into().expect("参数应为查询表、路线输出文件和测量轮数");
    let rounds: usize = rounds.parse().expect("测量轮数必须为正整数");
    let input = PathBuf::from(input);
    let text = fs::read_to_string(&input).expect("无法读取查询表");
    let mut maps = HashMap::new();
    let mut rows = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let fields: Vec<_> = line.split_whitespace().collect();
        assert_eq!(fields.len(), 8, "第 {} 行应有 8 列，实际为 {line}", i + 1);
        let path = input.parent().unwrap().join(fields[0]);
        maps.entry(fields[0]).or_insert_with(|| {
            fs::read(&path).unwrap_or_else(|e| panic!("读取 {} 失败 {e}", path.display()))
        });
        rows.push(fields);
    }
    let mut queries = Vec::new();
    for (i, fields) in rows.iter().enumerate() {
        let path = input.parent().unwrap().join(fields[0]);
        let raw = &maps[fields[0]];
        assert!(raw.len() >= 8, "{} 网格头过短，实际 {} 字节", path.display(), raw.len());
        let id = i32::from_le_bytes(raw[0..4].try_into().unwrap());
        let w = u16::from_le_bytes(raw[4..6].try_into().unwrap()) as usize;
        let h = u16::from_le_bytes(raw[6..8].try_into().unwrap()) as usize;
        let mesh = match fields[1] {
            "0" => false,
            "1" => true,
            mode => panic!("第 {} 行方向模式无效 {mode}", i + 1),
        };
        let grid = Grid::read(raw, id, w, h, mesh)
            .unwrap_or_else(|| panic!("{} 网格 {w}×{h} 无效，实际 {} 字节", path.display(), raw.len()));
        let number = |j: usize| {
            fields[j]
                .parse::<f32>()
                .unwrap_or_else(|e| panic!("第 {} 行第 {} 列 {} 无效 {e}", i + 1, j + 1, fields[j]))
        };
        let clearance = fields[7].parse::<f64>().expect("拐点间距无效");
        queries.push((grid, [number(2), number(3)], [number(4), number(5)], number(6), clearance));
    }
    assert!(rounds > 0 && !queries.is_empty(), "测量轮数和查询数必须大于零");
    let mut expected = Vec::new();
    let mut actual = Vec::new();
    let mut times = Vec::with_capacity(queries.len());
    for round in 0..=rounds {
        times.clear();
        actual.clear();
        for &(grid, from, to, range, clearance) in &queries {
            let begin = Instant::now();
            let path = black_box(grid.route_with_clearance(from, to, range, clearance));
            times.push(begin.elapsed().as_nanos());
            let words =
                std::iter::once(path.len() as u32).chain(path.into_iter().flatten().map(f32::to_bits));
            actual.extend(words.flat_map(u32::to_le_bytes));
        }
        if round == 0 {
            fs::write(&output, &actual).expect("无法保存预热路线");
            expected.clone_from(&actual);
            continue;
        }
        assert!(actual == expected, "第 {round} 轮的路线与预热结果不同");
        times.sort_unstable();
        let n = times.len();
        println!(
            "第 {round} 轮 {n} 条 总计 {} ns 中位数 {} ns P95 {} ns",
            times.iter().sum::<u128>(),
            times[n / 2],
            times[n * 95 / 100]
        );
    }
}
