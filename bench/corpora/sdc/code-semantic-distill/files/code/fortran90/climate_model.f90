! Couples atmosphere and ocean temperature grids.
! Acopla grades de temperatura da atmosfera e do oceano.
module climate_module
  implicit none
contains
  pure function climate_dot(a, b) result(res)
    real, intent(in) :: a(:), b(:)
    real :: res
    integer :: i
    res = 0.0
    do i = 1, size(a)
      res = res + a(i) * b(i)
    end do
  end function

  subroutine climate_solve(n, rhs)
    integer, intent(in) :: n
    real, intent(inout) :: rhs(:)
    integer :: i
    do i = 1, n
      rhs(i) = rhs(i) * 0.5 + real(i)
    end do
    do i = 1, 120
      rhs(i) = rhs(i) + real(i)
    end do
  end subroutine
end module
