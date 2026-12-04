import nexusIcon from "../assets/nexus-icon.png";

/** The Nexus Download Manager mark (`assets/brand/png/app-icon-256.png`). */
export function LogoMark({ size = 22 }: { size?: number; glass?: "white" | "indigo" }) {
  return (
    <img
      src={nexusIcon}
      width={size}
      height={size}
      alt=""
      aria-hidden="true"
      className="logo-mark"
      style={{
        display: "block",
        width: size,
        height: size,
        borderRadius: Math.round(size * 0.21),
        objectFit: "cover",
      }}
    />
  );
}

/** App icon tile used in the sidebar, onboarding, and About view. */
export function BrandTile({ size = 28 }: { size?: number }) {
  return (
    <span className="brand-tile" style={{ width: size, height: size, borderRadius: size * 0.21, overflow: "hidden" }}>
      <LogoMark size={size} />
    </span>
  );
}
