import React, { useEffect, useState } from "react";
import { Input } from "../../ui/Input";

interface SaveOnBlurInputProps
  extends Omit<React.ComponentProps<typeof Input>, "onChange" | "onBlur"> {
  value: string;
  /** Gets the text once the user leaves the field. */
  onBlur: (value: string) => void;
}

/** A text field that saves when the user leaves it. */
export const SaveOnBlurInput: React.FC<SaveOnBlurInputProps> = ({
  value,
  onBlur,
  ...props
}) => {
  const [localValue, setLocalValue] = useState(value);

  // Sync with prop changes
  useEffect(() => {
    setLocalValue(value);
  }, [value]);

  return (
    <Input
      {...props}
      value={localValue}
      onChange={(event) => setLocalValue(event.target.value)}
      onBlur={() => onBlur(localValue)}
      variant="compact"
    />
  );
};
