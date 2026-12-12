// 自己畫的簡單線條圖示（24×24），不用其他產品的圖示
const base = { className: "icon", viewBox: "0 0 24 24", fill: "none", stroke: "currentColor", strokeWidth: 1.8, strokeLinecap: "round", strokeLinejoin: "round" } as const;

export const IconHot = () => (
  <svg {...base} aria-hidden="true"><path d="M12 3c1 3.5 5 5.5 5 10a5 5 0 0 1-10 0c0-2.2 1.2-3.6 2.5-4.6.3 1.6 1.1 2.6 2.1 3.1C11.4 8.7 11.4 5.8 12 3z" /></svg>
);
export const IconBoards = () => (
  <svg {...base} aria-hidden="true"><rect x="4" y="4" width="6.5" height="6.5" rx="1.5" /><rect x="13.5" y="4" width="6.5" height="6.5" rx="1.5" /><rect x="4" y="13.5" width="6.5" height="6.5" rx="1.5" /><rect x="13.5" y="13.5" width="6.5" height="6.5" rx="1.5" /></svg>
);
export const IconCompose = () => (
  <svg {...base} aria-hidden="true"><path d="M12 5v14M5 12h14" /></svg>
);
export const IconBell = () => (
  <svg {...base} aria-hidden="true"><path d="M6 16V11a6 6 0 0 1 12 0v5l1.5 2h-15L6 16zM10 20.5a2.2 2.2 0 0 0 4 0" /></svg>
);
export const IconMe = () => (
  <svg {...base} aria-hidden="true"><circle cx="12" cy="8.5" r="3.5" /><path d="M5 20c1.2-3.6 3.8-5.5 7-5.5s5.8 1.9 7 5.5" /></svg>
);
export const IconBack = () => (
  <svg {...base} aria-hidden="true"><path d="M15 5l-7 7 7 7" /></svg>
);
export const IconSearch = () => (
  <svg {...base} aria-hidden="true"><circle cx="11" cy="11" r="6" /><path d="M20 20l-4.5-4.5" /></svg>
);
