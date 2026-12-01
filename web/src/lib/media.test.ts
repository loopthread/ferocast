import { describe, expect, it } from "vitest";
import { episodeOrder } from "@/lib/media";

const file = (id: number, path: string) => ({ id, path });

describe("episodeOrder", () => {
  it("sorts SxxEyy names by season and episode", () => {
    const files = [
      file(1, "Show.S02E01.mkv"),
      file(2, "Show.S01E10.mkv"),
      file(3, "Show.S01E02.mkv"),
    ];
    expect(episodeOrder(files).map((f) => f.id)).toEqual([3, 2, 1]);
  });

  it("understands 1x02, ep N and standalone numbers", () => {
    const files = [
      file(1, "Show ep 3.mkv"),
      file(2, "Show 1x02.mkv"),
      file(3, "Show 04.mkv"),
    ];
    expect(episodeOrder(files).map((f) => f.id)).toEqual([2, 1, 3]);
  });

  it("keeps the original order when nothing is numbered", () => {
    const files = [file(1, "Movie.720p.BluRay.mkv"), file(2, "Other.2024.mkv")];
    expect(episodeOrder(files).map((f) => f.id)).toEqual([1, 2]);
  });

  it("moves unnumbered files to the end", () => {
    const files = [file(1, "Extras.mkv"), file(2, "Show.S01E01.mkv")];
    expect(episodeOrder(files).map((f) => f.id)).toEqual([2, 1]);
  });

  it("does not mutate the input", () => {
    const files = [file(1, "Show.S01E02.mkv"), file(2, "Show.S01E01.mkv")];
    episodeOrder(files);
    expect(files.map((f) => f.id)).toEqual([1, 2]);
  });
});
