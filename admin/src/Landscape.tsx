import { memo } from 'react';

// Deterministic ridgelines keep the silhouette still across theme and data updates.
const noise = (i: number) => Math.abs((Math.sin(i * 17.73) * 12733.55) % 1);
function ridge(y: number, seed: number, amp: number) {
  let path = 'M0 900';
  for (let i = 0; i <= 400; i++) {
    const h =
      y +
      amp *
        (Math.sin(i / 52 + seed) * 55 +
          Math.cos(i / 19 + seed) * 15 +
          Math.sin(i / 8) * 6 +
          noise(i + seed) * 6);
    path += ' L' + i * 4 + ' ' + Math.round(h);
  }
  return path + ' V900Z';
}
function trees(side: number, foreground = false) {
  let path = '';
  for (let i = 0; i < 160; i++) {
    const x = Math.round(noise(i + side + 1) * (foreground ? 440 : 550));
    const ground = foreground ? 737 + x * 0.43 : 610 + Math.min(80, x * 0.27) + Math.max(0, x - 370) * 0.17;
    const y = Math.round(ground + noise(i + 2) * 12);
    const h = Math.round(14 + noise(i * 3 + side) * (foreground ? 193 : 111) * (1 - x / 560) ** 2);
    const point = (w: number, level: number) => Math.round(x + w * h) + ' ' + Math.round(y - level * h);
    path += 'M' + point(0, 1);
    for (const sign of [-1, 1]) {
      const levels = sign < 0 ? [0.75, 0.54, 0.34, 0.13] : [0.13, 0.34, 0.54, 0.75];
      for (const level of levels) {
        const width = (1 - level) * 0.19 + 0.035;
        if (sign > 0) path += 'L' + point(sign * width * 0.45, level + 0.05);
        path += 'L' + point(sign * width, level);
        if (sign < 0) path += 'L' + point(sign * width * 0.45, level + 0.05);
      }
      if (sign < 0) path += 'L' + point(-0.21, 0) + 'L' + point(0.21, 0);
    }
    path += 'Z';
  }
  return path;
}
const forest = [trees(1), trees(2)];
const foreground = [trees(1, true), trees(2, true)];
export const Landscape = memo(function Landscape({ banner = false }: { banner?: boolean }) {
  return (
    <svg
      className="scene"
      aria-hidden="true"
      viewBox={banner ? '340 100 1260 720' : '0 0 1600 930'}
      preserveAspectRatio={banner ? 'none' : 'xMidYMid slice'}
    >
      <defs>
        <linearGradient id="sky" x2="0" y2="1">
          <stop stopColor="var(--sky)" />
          <stop offset=".55" stopColor="var(--mist)" />
          <stop offset="1" stopColor="var(--horizon)" />
        </linearGradient>
        <linearGradient id="cliff" x2="0" y2="1">
          <stop stopColor="#457fc6" />
          <stop offset="1" stopColor="#c3dffc" />
        </linearGradient>
        <linearGradient id="lake" x2=".1" y2="1">
          <stop stopColor="#d6eaff" />
          <stop offset="1" stopColor="#4986c9" />
        </linearGradient>
        <radialGradient id="halo">
          <stop stopColor="#fff7d9" />
          <stop offset="1" stopColor="#fff7d9" stopOpacity="0" />
        </radialGradient>
        <linearGradient id="bank" x2="0.8" y2=".25">
          <stop stopColor="#123b79" />
          <stop offset="1" stopColor="#3874ae" />
        </linearGradient>
      </defs>
      <path fill="url(#sky)" d="M0 0H1600V714H0Z" />
      <g className="stars" fill="white">
        {Array.from({ length: 70 }, (_, i) => (
          <circle key={i} cx={noise(i) * 1600} cy={noise(i + 111) * 430} r={noise(i * 2) * 1.9} />
        ))}
      </g>
      <circle cx="1118" cy="330" r="290" fill="url(#halo)" className="halo" />
      {!banner && <circle cx="1118" cy="330" r="65" fill="#fffbea" />}
      <g fill="white" opacity=".4">
        <path d="M170 252q165-14 238-8t298 8q-320 6-536 0M890 376l281-8 94 5 240-3-195 10-350 2Z" />
        <path d="M70 398q140-25 355-10l340 15-510-2Z" />
      </g>
      <g className="terrain">
        <path d={ridge(528, 4, 1.6)} fill="#b2d3f1" />
        <path d={ridge(566, 3, 1.7)} fill="#91bce5" />
        <g fill="url(#cliff)">
          <path d="M700 660 951 520 985 524 1046 476 1101 501 1233 390 1265 401 1368 293 1415 346 1426 344 1475 421 1524 391 1600 442V710H700Z" />
          <path d="M0 428 96 386 122 398 175 324 238 404 255 398 308 455 386 489 418 478 468 522 523 528 725 697H0Z" />
        </g>
        <g fill="#eff8ff">
          <path d="m1157 454 76-64 32 11 103-108 47 53 11-2 49 77-60-51-9 10-38-66-10 49-19 10-12 33-8-25-65 64 18-29-41-9-12 22-9-8Z" />
          <path d="m80 393 16-7 26 12 53-74 63 80 17-6 53 57-52-34-10 9-53-48-30-37-6 48-18 26 3-19-42 20Z" />
        </g>
        <g fill="#345f9c" opacity=".34">
          <path d="M1368 314 1406 380 1415 370 1475 421 1524 391 1600 442V570L1415 447 1395 436Z" />
          <path d="M175 341 193 382 246 430 256 421 308 455 386 489 418 478 468 522 304 491 250 467 210 405Z" />
        </g>
        <path d={ridge(611, 0.4, 1.15)} fill="#6fa1d8" />
        <path d={ridge(649, 5, 1.25)} fill="#5489c1" />
        <path fill="url(#lake)" d="M0 681H1600V930H0Z" />
        {Array.from({ length: 100 }, (_, i) => (
          <path
            key={i}
            d={'M' + noise(i) * 1600 + ' ' + (682 + noise(i + 100) * 255) + 'h' + noise(i + 200) * 130}
            stroke="white"
            opacity={0.07 + noise(i + 11) * 0.4}
            strokeWidth={noise(i + 56) * 2}
          />
        ))}
        {[0, 1].map((i) => (
          <g key={i} transform={i ? 'translate(1600 34) scale(-1 1)' : ''} fill="url(#bank)">
            <path d="M0 600Q280 695 406 693L603 723 676 739H0Z" />
            <path d={forest[i]} />
            <path opacity=".35" d="M0 737H670L370 753 494 756 0 801Z" />
          </g>
        ))}
        <path
          fill="#143c72"
          d="M0 696Q153 755 217 762L281 795 362 818 400 827 0 834Z M1600 727 1433 783 1259 855 1130 879 1600 885Z"
        />
        <g fill="#102f5e" transform="translate(-10 0)">
          <path d={foreground[0]} />
        </g>
        <g fill="#102f5e" transform="translate(1610 14) scale(-1 1)">
          <path d={foreground[1]} />
        </g>
        <path fill="#102f5e" d="M0 726 225 818 408 899 503 930H0ZM1600 743 1321 850 1090 930H1600Z" />
      </g>
      <g stroke="var(--bird)" fill="none" strokeWidth="3" strokeLinecap="round">
        <path d="M355 256q14 1 21 10 8-12 23-15M408 276q9 0 15 7 7-8 16-9M959 268q11 0 18 9 8-10 18-11M1001 247q8 0 12 7 5-9 13-8" />
      </g>
    </svg>
  );
});
