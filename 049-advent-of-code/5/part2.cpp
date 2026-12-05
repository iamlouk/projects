#include <cassert>
#include <charconv>
#include <functional>
#include <iostream>
#include <set>
#include <string>
#include <vector>

using button = std::function<long(long)>;

static std::vector<std::string> buttonstext = {};
static std::vector<button> buttons = {};

static void press(unsigned x, std::set<long> &nums) {
  if (x >= 10000)
    return;
  if (!nums.insert(x).second)
    return;

  for (const auto &b : buttons) {
    long y = b(x);
    std::cout << x << " -> " << y << "\n";
    press(y, nums);
  }
}

int main() {
  std::string s = {};
  while (std::cin >> s) {
    assert(s.size() > 2 && s[0] == '[' && s[s.size() - 1] == ']');
    buttonstext.push_back(s);
    s = s.substr(1).substr(0, s.size() - 2);
    std::cout << "button " << s << ": " << std::flush;
    if (s[0] == '*') {
      long n = std::stol(s.substr(1));
      buttons.emplace_back([n](long x) { return x * n; });
      std::cout << "x *= " << n << "\n";
      continue;
    }
    if (s[0] == '/') {
      long n = std::stol(s.substr(1));
      buttons.emplace_back([n](long x) { return x / n; });
      std::cout << "x /= " << n << "\n";
      continue;
    }
    if (s == "oct") {
      buttons.emplace_back([](long x) -> long {
        char buf[16] = {};
        const auto [len, ec] = std::to_chars(buf, buf + sizeof(buf), x, 8);
        return std::stol(std::string(buf, len));
      });
      std::cout << "oct" << "\n";
      continue;
    }
    if (s == "bksp") {
      buttons.emplace_back([](long x) -> long { return x / 10; });
      std::cout << "x /= 10" << "\n";
      continue;
    }

    long n = 0;
    auto [end, ec] = std::from_chars(s.data(), s.data() + s.size(), n);
    if (end[0] == '\0') {
      buttons.emplace_back([n](long x) -> long { return x * 10 + n; });
      std::cout << "x * 10 + " << n << "\n";
      continue;
    }

    assert(end[0] == '-' && end[1] == '>');
    end += 2;
    long m = std::stol(std::string(end));
    char a = std::to_string(n)[0], b = std::to_string(m)[0];
    buttons.emplace_back([a, b](long x) -> long {
      auto s = std::to_string(x);
      for (unsigned i = 0; i < s.size(); i++)
        if (s[i] == a)
          s[i] = b;
      return std::stol(s);
    });
    std::cout << a << " -> " << b << "\n";
    continue;
  }

  std::set<long> nums = {};
  press(0, nums);

  long sum = 0;
  for (auto n : nums) {
    std::cout << n << "\n";
    sum += n;
  }

  std::cout << "\nsum: " << sum << "\n";
  return 0;
}
