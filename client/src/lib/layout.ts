import { useEffect, useState } from 'react'

/**
 * How the room screen splits into blocks: how many blocks go in each row,
 * top to bottom. Wide screens (desktop) favour columns; narrow ones (phones)
 * favour rows. A row with fewer blocks stretches them to fill the width.
 */
const WIDE: Record<number, number[]> = {
  1: [1],
  2: [2],
  3: [3],
  4: [2, 2],
  5: [3, 2],
  6: [3, 3],
  7: [4, 3],
  8: [4, 4],
}

const NARROW: Record<number, number[]> = {
  1: [1],
  2: [1, 1],
  3: [1, 1, 1],
  4: [2, 2],
  5: [2, 2, 1],
  6: [2, 2, 2],
  7: [2, 2, 2, 1],
  8: [2, 2, 2, 2],
}

export type GridLayout = {
  /** Number of grid columns and rows. */
  columns: number
  rows: number
  /** The most blocks in any one row (used to size names). */
  most: number
  /** How many columns each block spans, in order. */
  spans: number[]
}

const gcd = (a: number, b: number): number => (b === 0 ? a : gcd(b, a % b))
const lcm = (a: number, b: number) => (a * b) / gcd(a, b)

/**
 * Turn the row sizes into a CSS grid. Rows can hold different numbers of
 * blocks (e.g. 3 then 2), so the grid gets enough columns to divide evenly
 * for every row (6 here), and each block spans its share (2 or 3 columns).
 */
export function gridFor(count: number, wide: boolean): GridLayout {
  const sizes = (wide ? WIDE : NARROW)[count] ?? [count]
  const columns = sizes.reduce(lcm, 1)
  const spans = sizes.flatMap((size) => Array<number>(size).fill(columns / size))
  return { columns, rows: sizes.length, most: Math.max(...sizes), spans }
}

/** Same breakpoint as the home page: wider than 640px counts as "wide". */
const WIDE_QUERY = '(min-width: 641px)'

/**
 * A React "hook": true on wide screens, and it re-renders the component when
 * the window is resized across the breakpoint (e.g. rotating a tablet).
 */
export function useIsWide(): boolean {
  const [wide, setWide] = useState(() => matchMedia(WIDE_QUERY).matches)
  useEffect(() => {
    const query = matchMedia(WIDE_QUERY)
    const update = () => setWide(query.matches)
    query.addEventListener('change', update)
    return () => query.removeEventListener('change', update) // clean up on unmount
  }, [])
  return wide
}
