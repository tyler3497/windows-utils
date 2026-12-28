import type { ButtonHTMLAttributes, ReactNode } from "react";

interface IconButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  label: string;
  icon: ReactNode;
  active?: boolean;
  primary?: boolean;
}

export function IconButton({
  label,
  icon,
  active = false,
  primary = false,
  className = "",
  ...props
}: IconButtonProps) {
  return (
    <button
      className={`icon-transport ${primary ? "primary" : ""} ${active ? "active" : ""} ${className}`.trim()}
      type="button"
      title={label}
      aria-label={label}
      aria-pressed={active || undefined}
      {...props}
    >
      {icon}
    </button>
  );
}
