import React, { forwardRef } from "react";

export const Card = React.memo(
  forwardRef((props: { id: string }, ref: React.ForwardedRef<HTMLDivElement>) => {
    const useCardState = () => props.id;
    function onSelect() {
      return useCardState();
    }
    return <div ref={ref} onClick={onSelect} />;
  }),
);
