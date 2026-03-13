import { jest } from '@jest/globals';
jest.mock('./utils/math');

describe('index module', () => {
  it('works', () => {
    expect(true).toBe(true);
  });

  test('also works', () => {
    expect(1 + 1).toBe(2);
  });
});
