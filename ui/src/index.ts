// 給下游專案引用的入口：App 本體、預設設定與擴充點的型別、版面積木、資料來源。
// 用法見 docs/extending.md。
export { default as App } from "./app/App";
export { defaultConfig } from "./app/config";
export type { AppConfig, ArticleAction, DataSource, Nav, ScreenDef, ScreenProps, View } from "./app/config";
export { default as brand } from "./brand";
export type { Brand, Features } from "./brand";
export { api } from "./data/source";
export { End, Flow, Grow, Row, Split, Stack, Text } from "./ui/layout";
export type * from "./types";
