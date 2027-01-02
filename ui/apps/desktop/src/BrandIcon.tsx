/** The argus app mark, the same drawing as `crates/argus-app/icons/icon.svg`. */
export function BrandIcon({ size = 28 }: { size?: number }) {
  return (
    <svg
      className="brand-icon"
      width={size}
      height={size}
      viewBox="0 0 512 512"
      role="img"
      aria-label="argus"
    >
      <rect width="512" height="512" rx="114" fill="#101215" />
      <g fill="#f2b544">
        <circle cx="256" cy="256" r="58" />
        <circle cx="388" cy="256" r="19" />
        <circle cx="370.3" cy="190" r="19" />
        <circle cx="322" cy="141.7" r="19" />
        <circle cx="256" cy="124" r="19" />
        <circle cx="190" cy="141.7" r="19" />
        <circle cx="141.7" cy="190" r="19" />
        <circle cx="124" cy="256" r="19" />
        <circle cx="141.7" cy="322" r="19" />
        <circle cx="190" cy="370.3" r="19" />
        <circle cx="256" cy="388" r="19" />
        <circle cx="322" cy="370.3" r="19" />
        <circle cx="370.3" cy="322" r="19" />
      </g>
    </svg>
  );
}
