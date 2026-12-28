import React from "react";
import { InfoTooltip } from "./InfoTooltip";

interface SettingContainerProps {
  title: string;
  /** Shown in a tooltip next to the title. */
  description: string;
  children: React.ReactNode;
  layout?: "horizontal" | "stacked";
  disabled?: boolean;
  tooltipPosition?: "top" | "bottom";
  /** Horizontal only: the control takes the row's free width, for content that fits itself to it. */
  grow?: boolean;
}

/** One row of a `SettingsGroup`: a title and its control. */
export const SettingContainer: React.FC<SettingContainerProps> = ({
  title,
  description,
  children,
  layout = "horizontal",
  disabled = false,
  tooltipPosition = "top",
  grow = false,
}) => {
  const heading = (
    <>
      <h3 className={`text-sm font-medium ${disabled ? "opacity-50" : ""}`}>
        {title}
      </h3>
      <InfoTooltip
        text={description}
        placement={tooltipPosition === "bottom" ? "below" : "above"}
      />
    </>
  );

  if (layout === "stacked") {
    return (
      <div className="px-4 p-2">
        <div className="flex items-center gap-2 mb-2">{heading}</div>
        <div className="w-full">{children}</div>
      </div>
    );
  }

  return (
    <div
      className={`flex items-center justify-between min-h-12 px-4 p-2${grow ? " gap-4" : ""}`}
    >
      <div className={grow ? "max-w-2/3 shrink-0" : "max-w-2/3"}>
        <div className="flex items-center gap-2">{heading}</div>
      </div>
      <div
        className={
          grow ? "relative flex min-w-0 flex-1 justify-end" : "relative"
        }
      >
        {children}
      </div>
    </div>
  );
};
