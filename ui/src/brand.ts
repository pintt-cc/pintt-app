// 品牌設定：唯一來源是 repo 根目錄的 brand/brand.json（Rust 外殼也讀同一份）。
import brand from "../../brand/brand.json";

export type Brand = typeof brand;
export type Features = Brand["features"];
export default brand;
