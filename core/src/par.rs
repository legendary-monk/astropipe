//! Shares work on pictures between the processor cores. A browser worker has one thread, so there
//! the same work runs in order. The result never depends on the number of threads.

#[cfg(not(target_arch = "wasm32"))]
use rayon::prelude::*;

/// Rows that one thread takes at a time.
const ROWS: usize = 16;

/// Less work than this is done before another thread would wake up.
#[cfg(not(target_arch = "wasm32"))]
const SMALL: usize = 1 << 15;

/// Calls `f` with the number and the values of each block of `size` values.
pub(crate) fn blocks<T: Send>(data: &mut [T], size: usize, f: impl Fn(usize, &mut [T]) + Sync + Send) {
    let size = size.max(1);
    #[cfg(not(target_arch = "wasm32"))]
    if data.len() > SMALL {
        return data.par_chunks_mut(size).enumerate().for_each(|(k, block)| f(k, block));
    }
    data.chunks_mut(size).enumerate().for_each(|(k, block)| f(k, block));
}

/// Calls `f` with the number and the values of each row.
pub(crate) fn rows<T: Send>(data: &mut [T], width: usize, f: impl Fn(usize, &mut [T]) + Sync + Send) {
    let width = width.max(1);
    blocks(data, ROWS * width, |k, block| {
        block.chunks_mut(width).enumerate().for_each(|(y, row)| f(k * ROWS + y, row));
    });
}

/// Calls `f` with the position and the value of each pixel.
pub(crate) fn each<T: Send>(data: &mut [T], f: impl Fn(usize, &mut T) + Sync + Send) {
    const SIZE: usize = 1 << 16;
    blocks(data, SIZE, |k, block| block.iter_mut().enumerate().for_each(|(i, v)| f(k * SIZE + i, v)));
}

/// Calls `f` with the position and the three colours of each pixel.
pub(crate) fn pixels(rgb: &mut [Vec<f32>; 3], f: impl Fn(usize, [f32; 3]) -> [f32; 3] + Sync + Send) {
    const SIZE: usize = 1 << 16;
    let [r, g, b] = rgb;
    let work = |k: usize, r: &mut [f32], g: &mut [f32], b: &mut [f32]| {
        for (i, ((r, g), b)) in r.iter_mut().zip(g).zip(b).enumerate() {
            [*r, *g, *b] = f(k * SIZE + i, [*r, *g, *b]);
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    r.par_chunks_mut(SIZE)
        .zip(g.par_chunks_mut(SIZE))
        .zip(b.par_chunks_mut(SIZE))
        .enumerate()
        .for_each(|(k, ((r, g), b))| work(k, r, g, b));
    #[cfg(target_arch = "wasm32")]
    r.chunks_mut(SIZE)
        .zip(g.chunks_mut(SIZE))
        .zip(b.chunks_mut(SIZE))
        .enumerate()
        .for_each(|(k, ((r, g), b))| work(k, r, g, b));
}

/// The results of `f` for the numbers below `n`, in order.
pub(crate) fn map<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync + Send) -> Vec<T> {
    #[cfg(not(target_arch = "wasm32"))]
    return (0..n).into_par_iter().map(f).collect();
    #[cfg(target_arch = "wasm32")]
    (0..n).map(f).collect()
}
