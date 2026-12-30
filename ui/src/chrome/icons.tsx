/** Line icons on a 16 px grid, 1.5 px strokes, drawn in the current text colour. */

import type { ReactNode, SVGProps } from "react";

type IconProps = Omit<SVGProps<SVGSVGElement>, "children"> & { size?: number };

function Icon({ size = 16, children, ...rest }: IconProps & { children: ReactNode }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.5}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
      {...rest}
    >
      {children}
    </svg>
  );
}

export const PlayIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M5 3.2v9.6L12.5 8 5 3.2Z" fill="currentColor" stroke="none" />
  </Icon>
);

export const PlayFileIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M3 2.2v11.6L9.5 8 3 2.2Z" fill="currentColor" stroke="none" />
    <path d="M12 3v10" />
  </Icon>
);

export const StopIcon = (props: IconProps) => (
  <Icon {...props}>
    <rect x="4" y="4" width="8" height="8" rx="1" fill="currentColor" stroke="none" />
  </Icon>
);

export const FileIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M4 1.75h5L12.25 5v9.25H4V1.75Z" />
    <path d="M9 1.75V5h3.25" />
  </Icon>
);

export const FolderIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M1.75 4.25V12.5h12.5V5.5H8L6.5 3.5H1.75v.75Z" />
  </Icon>
);

export const HomeIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M2 7.75 8 2.5l6 5.25M3.75 6.5v7h8.5v-7" />
  </Icon>
);

export const TableIcon = (props: IconProps) => (
  <Icon {...props}>
    <rect x="1.75" y="2.75" width="12.5" height="10.5" rx="1" />
    <path d="M1.75 6.25h12.5M1.75 9.75h12.5M6 2.75v10.5" />
  </Icon>
);

export const ChevronIcon = ({
  direction = "right",
  ...props
}: IconProps & { direction?: "right" | "down" | "left" | "up" }) => {
  const rotate = { right: 0, down: 90, left: 180, up: 270 }[direction];
  return (
    <Icon {...props}>
      <path d="M6 3.5 10.5 8 6 12.5" transform={`rotate(${rotate} 8 8)`} />
    </Icon>
  );
};

export const CopyIcon = (props: IconProps) => (
  <Icon {...props}>
    <rect x="5.25" y="5.25" width="8" height="8.5" rx="1" />
    <path d="M10.75 5.25v-2.5h-8v8.5h2.5" />
  </Icon>
);

export const CheckIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="m3 8.5 3.25 3.25L13 4.75" />
  </Icon>
);

export const DownloadIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M8 2v8.25M4.75 7.25 8 10.5l3.25-3.25M2.75 13.25h10.5" />
  </Icon>
);

export const UploadIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M8 10.5V2.25M4.75 5.5 8 2.25l3.25 3.25M2.75 13.25h10.5" />
  </Icon>
);

/** A newer version of the app: an arrow up, in a circle. */
export const UpdateIcon = (props: IconProps) => (
  <Icon {...props}>
    <circle cx="8" cy="8" r="6.25" />
    <path d="M8 11V5M5.5 7.5 8 5l2.5 2.5" />
  </Icon>
);

export const GearIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M6.69 3.28 6.88 1.5h2.24l.19 1.78 1.11.46 1.39-1.13 1.58 1.58-1.13 1.39.46 1.11 1.78.19v2.24l-1.78.19-.46 1.11 1.13 1.39-1.58 1.58-1.39-1.13-1.11.46-.19 1.78H6.88l-.19-1.78-1.11-.46-1.39 1.13-1.58-1.58 1.13-1.39-.46-1.11-1.78-.19V6.88l1.78-.19.46-1.11-1.13-1.39 1.58-1.58 1.39 1.13 1.11-.46Z" />
    <circle cx="8" cy="8" r="2" />
  </Icon>
);

export const LockIcon = (props: IconProps) => (
  <Icon {...props}>
    <rect x="3.25" y="7.25" width="9.5" height="6.5" rx="1.25" />
    <path d="M5.5 7.25V5.25a2.5 2.5 0 0 1 5 0v2" />
  </Icon>
);

export const CloseIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="m4 4 8 8M12 4l-8 8" />
  </Icon>
);

export const AlertIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M8 1.75 14.75 13.5H1.25L8 1.75Z" />
    <path d="M8 6.25v3.5" />
    <circle cx="8" cy="11.6" r="0.6" fill="currentColor" stroke="none" />
  </Icon>
);

export const InfoIcon = (props: IconProps) => (
  <Icon {...props}>
    <circle cx="8" cy="8" r="6.25" />
    <path d="M8 7.25v4" />
    <circle cx="8" cy="5" r="0.6" fill="currentColor" stroke="none" />
  </Icon>
);

export const SunIcon = (props: IconProps) => (
  <Icon {...props}>
    <circle cx="8" cy="8" r="2.75" />
    <path d="M8 1.25v1.5M8 13.25v1.5M1.25 8h1.5M13.25 8h1.5M3.2 3.2l1.1 1.1M11.7 11.7l1.1 1.1M3.2 12.8l1.1-1.1M11.7 4.3l1.1-1.1" />
  </Icon>
);

export const MoonIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M13.5 9.6A5.75 5.75 0 0 1 6.4 2.5a5.75 5.75 0 1 0 7.1 7.1Z" />
  </Icon>
);

export const MonitorIcon = (props: IconProps) => (
  <Icon {...props}>
    <rect x="1.75" y="2.75" width="12.5" height="8.5" rx="1" />
    <path d="M5.5 13.75h5M8 11.25v2.5" />
  </Icon>
);

export const PlusIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M8 3v10M3 8h10" />
  </Icon>
);

export const SaveIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M2.75 2.75h8.5l2 2v8.5H2.75V2.75Z" />
    <path d="M5.25 2.75v3.5h5v-3.5M5.25 13.25v-4h5.5v4" />
  </Icon>
);

export const TagIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M1.75 2.75h5.5l7 7-4.5 4.5-7-7v-4.5h-1Z" />
    <circle cx="5" cy="6" r="0.9" fill="currentColor" stroke="none" />
  </Icon>
);

export const TargetIcon = (props: IconProps) => (
  <Icon {...props}>
    <circle cx="8" cy="8" r="5.75" />
    <circle cx="8" cy="8" r="2" />
  </Icon>
);

export const TrashIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M2.75 4.25h10.5M6.25 4.25v-1.5h3.5v1.5M4.25 4.25l.5 9h6.5l.5-9" />
  </Icon>
);

export const EnterIcon = (props: IconProps) => (
  <Icon {...props}>
    <path d="M13 3.5v5.25H4M6.5 6.25 4 8.75l2.5 2.5" />
  </Icon>
);
