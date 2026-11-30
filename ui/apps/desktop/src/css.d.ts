import "react";

declare module "react" {
  interface CSSProperties {
    /** The least width of a `.grid` cell (styles.css). */
    "--cell"?: string;
  }
}
