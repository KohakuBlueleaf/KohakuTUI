//! One row or column: how many cells each part of it gets.

/// What a part asks for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Want {
    Cells(u16),
    Share(f64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Part {
    pub want: Want,
    pub min: u16,
    pub max: u16,
}

/// Divides `total` cells. Short of them, the parts with a size of their own give way down to
/// their least, in the order `giving`, then the shares, which keep `floor` cells each, then the
/// first ones again to nothing.
pub(super) fn divide(total: u16, parts: &[Part], giving: &[usize], floor: u16) -> Vec<u16> {
    let total = usize::from(total);
    let own = |p: &Part| match p.want {
        Want::Cells(n) => Some(usize::from(n)),
        Want::Share(_) => None,
    };
    let mut out: Vec<usize> = parts.iter().map(|p| own(p).unwrap_or(0)).collect();
    let shares: Vec<usize> = (0..parts.len())
        .filter(|&i| own(&parts[i]).is_none())
        .collect();
    let least: usize = shares.iter().map(|&i| usize::from(parts[i].min)).sum();

    for (to_least, for_shares) in [(true, least), (false, shares.len() * usize::from(floor))] {
        let mut over = (out.iter().sum::<usize>() + for_shares).saturating_sub(total);
        for &i in giving {
            let keep = if to_least {
                usize::from(parts[i].min)
            } else {
                0
            };
            let cut = over.min(out[i].saturating_sub(keep));
            out[i] -= cut;
            over -= cut;
        }
    }

    let rest = total.saturating_sub(out.iter().sum());
    for (i, n) in shared(rest, parts, shares, least <= rest) {
        out[i] = n;
    }
    out.into_iter().map(|n| n as u16).collect()
}

/// Gives `rest` cells to the parts `open` by their shares, within their limits; the lower ones
/// only when they `fit`.
fn shared(rest: usize, parts: &[Part], mut open: Vec<usize>, fit: bool) -> Vec<(usize, usize)> {
    let weight = |i: usize| match parts[i].want {
        Want::Share(w) => w,
        Want::Cells(_) => 0.0,
    };
    let mut rest = rest;
    let mut out = Vec::new();
    while !open.is_empty() {
        let whole: f64 = open.iter().map(|&i| weight(i)).sum();
        let fair: Vec<f64> = open
            .iter()
            .map(|&i| match whole > 0.0 {
                true => rest as f64 * weight(i) / whole,
                false => rest as f64 / open.len() as f64,
            })
            .collect();
        // a part at its limit leaves the others another fair share
        let stuck = (0..open.len())
            .find(|&at| fit && fair[at] < f64::from(parts[open[at]].min))
            .map(|at| (at, parts[open[at]].min))
            .or_else(|| {
                let large = |&at: &usize| fair[at] > f64::from(parts[open[at]].max);
                let at = (0..open.len()).find(large)?;
                Some((at, parts[open[at]].max))
            });
        if let Some((at, limit)) = stuck {
            let n = usize::from(limit).min(rest);
            rest -= n;
            out.push((open.remove(at), n));
            continue;
        }
        let mut sizes: Vec<usize> = fair.iter().map(|f| *f as usize).collect();
        let left = rest - sizes.iter().sum::<usize>();
        sizes.iter_mut().take(left).for_each(|n| *n += 1);
        out.extend(open.drain(..).zip(sizes));
    }
    out
}
