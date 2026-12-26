/** Positions of rows or columns along one direction, in unzoomed pixels. */
export class Axis {
  private keys: number[] = [];
  /** Total size difference from the default, up to and including each key. */
  private sums: number[] = [];
  private sizes = new Map<number, number>();

  constructor(
    readonly count: number,
    readonly def: number,
    overrides: Record<string, number> = {},
  ) {
    let sum = 0;
    for (const k of Object.keys(overrides).map(Number).sort((a, b) => a - b)) {
      const size = overrides[k];
      this.sizes.set(k, size);
      sum += size - def;
      this.keys.push(k);
      this.sums.push(sum);
    }
  }

  size(i: number): number {
    return this.sizes.get(i) ?? this.def;
  }

  /** Where item `i` starts. */
  pos(i: number): number {
    let lo = 0;
    let hi = this.keys.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (this.keys[mid] < i) lo = mid + 1;
      else hi = mid;
    }
    return i * this.def + (lo ? this.sums[lo - 1] : 0);
  }

  /** The visible item at a position. */
  at(px: number): number {
    let lo = 0;
    let hi = this.count - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (this.pos(mid) <= px) lo = mid;
      else hi = mid - 1;
    }
    return lo;
  }

  /** The nearest item with a size, looking in the given direction first. */
  visible(i: number, step: 1 | -1): number {
    for (const s of [step, -step]) {
      for (let j = i; j >= 0 && j < this.count; j += s) if (this.size(j) > 0) return j;
    }
    return i;
  }
}
