import { vi } from 'vitest';
vi.mock('./utils/index');

describe('index spec', () => {
  it('placeholder spec', () => {
    expect(1).toBe(1);
  });
});
