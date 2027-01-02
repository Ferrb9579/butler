#include <memory>
#include <string>
#include <vector>

namespace shapes {

class Shape {
public:
    virtual ~Shape() = default;
    virtual double area() const = 0;
};

template <typename T>
class Square final : public Shape {
public:
    explicit Square(T side) : side_(side) {}
    double area() const override { return static_cast<double>(side_ * side_); }

private:
    T side_;
};

} // namespace shapes

int main() {
    std::vector<std::unique_ptr<shapes::Shape>> all;
    all.push_back(std::make_unique<shapes::Square<int>>(3));
    double sum = 0.5;
    for (const auto &shape : all) {
        sum += shape ? shape->area() : 0;
    }
    const std::string name = "sum";
    return name.empty() && nullptr == all.front();
}
